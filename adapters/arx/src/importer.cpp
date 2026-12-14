// SPDX-License-Identifier: MIT OR Apache-2.0
// CADF -> AcDbDatabase importer for AutoCAD ObjectARX and BricsCAD BRX.

#include "importer.hpp"

#include <algorithm>
#include <array>
#include <cmath>
#include <cstdint>
#include <string>
#include <string_view>
#include <unordered_map>
#include <vector>

#include "cadf.h"
#include "host_compat.hpp"
#include "sidecar.hpp"
#include "utf8_conv.hpp"

namespace cadf_arx {

namespace {

struct CadfDocGuard {
    CadfDoc* doc = nullptr;
    ~CadfDocGuard() {
        if (doc != nullptr) {
            cadf_doc_free(doc);
        }
    }
    CadfDocGuard(const CadfDocGuard&) = delete;
    CadfDocGuard& operator=(const CadfDocGuard&) = delete;
    CadfDocGuard() = default;
};

struct CadfSpaceReaderGuard {
    CadfSpaceReader* reader = nullptr;
    ~CadfSpaceReaderGuard() {
        if (reader != nullptr) {
            cadf_space_reader_free(reader);
        }
    }
    CadfSpaceReaderGuard(const CadfSpaceReaderGuard&) = delete;
    CadfSpaceReaderGuard& operator=(const CadfSpaceReaderGuard&) = delete;
    CadfSpaceReaderGuard() = default;
};

struct CadfBatchGuard {
    CadfReadBatchView* batch = nullptr;
    ~CadfBatchGuard() {
        if (batch != nullptr) {
            cadf_read_batch_free(batch);
        }
    }
    CadfBatchGuard(const CadfBatchGuard&) = delete;
    CadfBatchGuard& operator=(const CadfBatchGuard&) = delete;
    CadfBatchGuard() = default;
};

struct CadfByteBufferGuard {
    CadfByteBuffer* buf = nullptr;
    ~CadfByteBufferGuard() {
        if (buf != nullptr) {
            cadf_byte_buffer_free(buf);
        }
    }
    CadfByteBufferGuard(const CadfByteBufferGuard&) = delete;
    CadfByteBufferGuard& operator=(const CadfByteBufferGuard&) = delete;
    CadfByteBufferGuard() = default;
};

struct ScopedUndoDisable {
    AcDbDatabase* db = nullptr;
    bool was_recording = false;
    explicit ScopedUndoDisable(AcDbDatabase* target_db) : db(target_db) {
        if (db != nullptr) {
            was_recording = db->undoRecording();
            if (was_recording) {
                db->disableUndoRecording(true);
            }
        }
    }
    ~ScopedUndoDisable() {
        if (db != nullptr && was_recording) {
            db->disableUndoRecording(false);
        }
    }
    ScopedUndoDisable(const ScopedUndoDisable&) = delete;
    ScopedUndoDisable& operator=(const ScopedUndoDisable&) = delete;
};

std::string_view sv_from_cadf(CadfStrView v) {
    if (v.ptr == nullptr || v.len == 0) {
        return {};
    }
    return std::string_view(reinterpret_cast<const char*>(v.ptr), v.len);
}

std::string last_ffi_err(const char* ctx) {
    const char* msg = cadf_last_error_message();
    if (msg != nullptr && msg[0] != '\0') {
        return std::string(ctx) + ": " + msg;
    }
    return std::string(ctx);
}

AcCmColor to_accm_color(const CadfColor& c) {
    AcCmColor out;
    switch (c.tag) {
        case CADF_COLOR_BY_LAYER:
            out.setColorIndex(256);
            break;
        case CADF_COLOR_BY_BLOCK:
            out.setColorIndex(0);
            break;
        case CADF_COLOR_INDEX:
            out.setColorIndex(static_cast<Adesk::UInt16>(c.r));
            break;
        case CADF_COLOR_TRUE_COLOR:
            out.setRGB(c.r, c.g, c.b);
            break;
        default:
            out.setColorIndex(256);
            break;
    }
    return out;
}

AcDb::LineWeight to_acdb_lineweight(std::int16_t lw) {
    switch (lw) {
        case -3: return AcDb::kLnWtByLwDefault;
        case -2: return AcDb::kLnWtByBlock;
        case -1: return AcDb::kLnWtByLayer;
        default: break;
    }
    if (lw < 0) {
        return AcDb::kLnWtByLayer;
    }
    static constexpr AcDb::LineWeight kValidWeights[] = {
        AcDb::kLnWt000, AcDb::kLnWt005, AcDb::kLnWt009, AcDb::kLnWt013,
        AcDb::kLnWt015, AcDb::kLnWt018, AcDb::kLnWt020, AcDb::kLnWt025,
        AcDb::kLnWt030, AcDb::kLnWt035, AcDb::kLnWt040, AcDb::kLnWt050,
        AcDb::kLnWt053, AcDb::kLnWt060, AcDb::kLnWt070, AcDb::kLnWt080,
        AcDb::kLnWt090, AcDb::kLnWt100, AcDb::kLnWt106, AcDb::kLnWt120,
        AcDb::kLnWt140, AcDb::kLnWt158, AcDb::kLnWt200, AcDb::kLnWt211
    };
    AcDb::LineWeight best = AcDb::kLnWt000;
    int best_diff = std::abs(static_cast<int>(lw) - static_cast<int>(best));
    for (AcDb::LineWeight cand : kValidWeights) {
        const int diff = std::abs(static_cast<int>(lw) - static_cast<int>(cand));
        if (diff < best_diff) {
            best_diff = diff;
            best = cand;
        }
    }
    return best;
}

AcGeVector3d read_normal(const bool* has_ext, const double (*exts)[3], std::size_t idx) {
    if (has_ext != nullptr && exts != nullptr && has_ext[idx]) {
        AcGeVector3d v(exts[idx][0], exts[idx][1], exts[idx][2]);
        const double len = v.length();
        if (len > 1e-12) {
            return v / len;
        }
    }
    return AcGeVector3d::kZAxis;
}

bool iequals_ascii(std::string_view a, std::string_view b) {
    if (a.size() != b.size()) {
        return false;
    }
    for (std::size_t i = 0; i < a.size(); ++i) {
        unsigned char ca = static_cast<unsigned char>(a[i]);
        unsigned char cb = static_cast<unsigned char>(b[i]);
        if (ca >= 'A' && ca <= 'Z') ca = static_cast<unsigned char>(ca - 'A' + 'a');
        if (cb >= 'A' && cb <= 'Z') cb = static_cast<unsigned char>(cb - 'A' + 'a');
        if (ca != cb) return false;
    }
    return true;
}

bool clear_btr_entities(AcDbBlockTableRecord* btr, bool preserve_viewports) {
    if (btr == nullptr) {
        return false;
    }
    AcDbBlockTableRecordIterator* raw_it = nullptr;
    if (btr->newIterator(raw_it) != Acad::eOk || raw_it == nullptr) {
        return false;
    }
    std::vector<AcDbObjectId> to_erase;
    for (; !raw_it->done(); raw_it->step()) {
        AcDbObjectId ent_id;
        if (raw_it->getEntityId(ent_id) == Acad::eOk && !ent_id.isNull()) {
            to_erase.push_back(ent_id);
        }
    }
    delete raw_it;

    bool preserved_existing = false;
    for (const AcDbObjectId& id : to_erase) {
        AcDbObjectPointer<AcDbEntity> ent(id, AcDb::kForWrite);
        if (ent.openStatus() == Acad::eOk) {
            if (preserve_viewports) {
                if (auto* vp = AcDbViewport::cast(ent.object());
                    vp != nullptr && vp->number() == 1 && !read_entity_id(vp).has_value()) {
                    preserved_existing = true;
                    continue;
                }
            }
            if (ent->erase() != Acad::eOk) {
                preserved_existing = true;
            }
        }
    }

    // Clear any stale draw-order sortents table on this BTR so fresh imports start clean.
    AcDbSortentsTable* raw_sort = nullptr;
    if (btr->getSortentsTable(raw_sort, AcDb::kForWrite, false) == Acad::eOk &&
        raw_sort != nullptr) {
        AcDbObjectPointer<AcDbSortentsTable> sort_tbl;
        sort_tbl.acquire(raw_sort);
        sort_tbl->erase();
    }
    return preserved_existing;
}

void unlock_and_thaw_all_layers(AcDbDatabase* db) {
    if (db == nullptr) {
        return;
    }
    AcDbLayerTable* raw_tbl = nullptr;
    if (db->getLayerTable(raw_tbl, AcDb::kForRead) != Acad::eOk || raw_tbl == nullptr) {
        return;
    }
    AcDbObjectPointer<AcDbLayerTable> tbl;
    tbl.acquire(raw_tbl);

    AcDbLayerTableIterator* raw_it = nullptr;
    if (tbl->newIterator(raw_it) != Acad::eOk || raw_it == nullptr) {
        return;
    }
    std::vector<AcDbObjectId> layer_ids;
    for (; !raw_it->done(); raw_it->step()) {
        AcDbObjectId lid;
        if (raw_it->getRecordId(lid) == Acad::eOk && !lid.isNull()) {
            layer_ids.push_back(lid);
        }
    }
    delete raw_it;

    for (const AcDbObjectId& lid : layer_ids) {
        AcDbObjectPointer<AcDbLayerTableRecord> rec(lid, AcDb::kForWrite);
        if (rec.openStatus() == Acad::eOk) {
            if (rec->isLocked()) {
                rec->setIsLocked(false);
            }
            if (rec->isFrozen()) {
                rec->setIsFrozen(false);
            }
        }
    }
}

void clear_all_database_entities(AcDbDatabase* db) {
    if (db == nullptr) {
        return;
    }
    AcDbBlockTable* raw_bt = nullptr;
    if (db->getBlockTable(raw_bt, AcDb::kForRead) != Acad::eOk || raw_bt == nullptr) {
        return;
    }
    AcDbObjectPointer<AcDbBlockTable> bt;
    bt.acquire(raw_bt);

    AcDbObjectId ms_btr_id;
    bt->getAt(ACDB_MODEL_SPACE, ms_btr_id);

    AcDbBlockTableIterator* raw_it = nullptr;
    if (bt->newIterator(raw_it) != Acad::eOk || raw_it == nullptr) {
        return;
    }
    std::vector<AcDbObjectId> btr_ids;
    for (; !raw_it->done(); raw_it->step()) {
        AcDbObjectId bid;
        if (raw_it->getRecordId(bid) == Acad::eOk && !bid.isNull()) {
            btr_ids.push_back(bid);
        }
    }
    delete raw_it;

    for (const AcDbObjectId& bid : btr_ids) {
        AcDbObjectPointer<AcDbBlockTableRecord> btr(bid, AcDb::kForWrite);
        if (btr.openStatus() != Acad::eOk) {
            continue;
        }
        if (btr->isAnonymous() || btr->isFromExternalReference()) {
            continue;
        }
        if (bid == ms_btr_id) {
            clear_btr_entities(btr.object(), false);
        } else if (btr->isLayout()) {
            clear_btr_entities(btr.object(), true);
        } else {
            const ACHAR* name_w = nullptr;
            if (btr->getName(name_w) == Acad::eOk && name_w != nullptr) {
                const std::string name = achar_to_utf8(name_w);
                if (!name.empty() && name[0] != '*') {
                    clear_btr_entities(btr.object(), false);
                }
            }
        }
    }
}

void erase_stale_blocks(AcDbDatabase* db, const CadfDoc* doc) {
    if (db == nullptr || doc == nullptr) {
        return;
    }
    std::vector<std::string> incoming_blocks;
    const std::size_t blk_count = cadf_doc_block_def_count(doc);
    incoming_blocks.reserve(blk_count);
    for (std::size_t i = 0; i < blk_count; ++i) {
        CadfBlockDefInfo info{};
        if (cadf_doc_get_block_def(doc, i, &info) == CADF_OK) {
            const std::string_view sv = sv_from_cadf(info.name);
            if (!sv.empty()) {
                incoming_blocks.emplace_back(sv);
            }
        }
    }

    auto is_incoming = [&](std::string_view name) {
        for (const auto& inc : incoming_blocks) {
            if (iequals_ascii(inc, name)) {
                return true;
            }
        }
        return false;
    };

    AcDbBlockTable* raw_bt = nullptr;
    if (db->getBlockTable(raw_bt, AcDb::kForRead) != Acad::eOk || raw_bt == nullptr) {
        return;
    }
    AcDbObjectPointer<AcDbBlockTable> bt;
    bt.acquire(raw_bt);

    AcDbBlockTableIterator* raw_it = nullptr;
    if (bt->newIterator(raw_it) != Acad::eOk || raw_it == nullptr) {
        return;
    }
    std::vector<AcDbObjectId> stale_ids;
    for (; !raw_it->done(); raw_it->step()) {
        AcDbBlockTableRecord* raw_btr = nullptr;
        if (raw_it->getRecord(raw_btr, AcDb::kForRead) != Acad::eOk || raw_btr == nullptr) {
            continue;
        }
        AcDbObjectPointer<AcDbBlockTableRecord> btr;
        btr.acquire(raw_btr);
        if (btr->isLayout() || btr->isAnonymous() || btr->isFromExternalReference()) {
            continue;
        }
        const ACHAR* name_w = nullptr;
        if (btr->getName(name_w) != Acad::eOk || name_w == nullptr) {
            continue;
        }
        const std::string name = achar_to_utf8(name_w);
        if (name.empty() || name[0] == '*') {
            continue;
        }
        if (!is_incoming(name)) {
            stale_ids.push_back(btr->objectId());
        }
    }
    delete raw_it;

    for (const AcDbObjectId& bid : stale_ids) {
        AcDbObjectPointer<AcDbBlockTableRecord> btr(bid, AcDb::kForWrite);
        if (btr.openStatus() == Acad::eOk) {
            if (btr->erase() != Acad::eOk) {
                clear_cadf_xdata(btr.object());
            }
        }
    }
}

struct ImportTables {
    std::unordered_map<std::uint32_t, AcDbObjectId> linetypes;
    std::unordered_map<std::uint32_t, AcDbObjectId> text_styles;
    std::unordered_map<std::uint32_t, AcDbObjectId> layers;
    std::unordered_map<std::uint32_t, AcDbObjectId> blocks;
    std::unordered_map<std::uint32_t, AcDbObjectId> dim_styles;
    std::unordered_map<std::uint32_t, AcDbObjectId> mleader_styles;
    std::unordered_map<std::uint32_t, AcDbObjectId> table_styles;
    AcDbObjectId default_layer_id;
    AcDbObjectId default_text_style_id;
    AcDbObjectId default_dim_style_id;
    AcDbObjectId default_mleader_style_id;
    AcDbObjectId default_table_style_id;
};

void apply_common_props(AcDbEntity* ent, const CadfCommonProps& cp, const ImportTables& tables) {
    if (ent == nullptr) {
        return;
    }
    auto layer_it = tables.layers.find(cp.layer_id);
    if (layer_it != tables.layers.end() && !layer_it->second.isNull()) {
        ent->setLayer(layer_it->second);
    } else if (!tables.default_layer_id.isNull()) {
        ent->setLayer(tables.default_layer_id);
    }

    if (cp.has_color) {
        ent->setColor(to_accm_color(cp.color));
    } else if ((cp.flags & CADF_ENTITY_FLAG_BY_BLOCK) != 0) {
        AcCmColor c;
        c.setColorIndex(0);
        ent->setColor(c);
    } else {
        AcCmColor c;
        c.setColorIndex(256);
        ent->setColor(c);
    }

    if (cp.has_linetype_id) {
        auto lt_it = tables.linetypes.find(cp.linetype_id);
        if (lt_it != tables.linetypes.end() && !lt_it->second.isNull()) {
            ent->setLinetype(lt_it->second);
        }
    }

    if (cp.has_lineweight) {
        ent->setLineWeight(to_acdb_lineweight(cp.lineweight));
    } else {
        ent->setLineWeight(AcDb::kLnWtByLayer);
    }

    if (cp.has_ltscale && cp.ltscale > 0.0) {
        ent->setLinetypeScale(cp.ltscale);
    }

    if (cp.has_transparency) {
        AcCmTransparency tr;
        tr.setAlpha(cp.transparency);
        ent->setTransparency(tr);
    }

    const bool visible = (cp.flags & CADF_ENTITY_FLAG_VISIBLE) != 0;
    ent->setVisibility(visible ? AcDb::kVisible : AcDb::kInvisible);
}

bool upsert_linetypes(AcDbDatabase* db, const CadfDoc* doc, ImportTables& tables, std::string& err) {
    AcDbLinetypeTable* raw_tbl = nullptr;
    if (db->getLinetypeTable(raw_tbl, AcDb::kForRead) != Acad::eOk || raw_tbl == nullptr) {
        err = "failed to open AcDbLinetypeTable";
        return false;
    }
    AcDbObjectPointer<AcDbLinetypeTable> tbl;
    tbl.acquire(raw_tbl);

    const std::size_t count = cadf_doc_linetype_count(doc);
    for (std::size_t i = 0; i < count; ++i) {
        CadfLinetypeInfo info{};
        if (cadf_doc_get_linetype(doc, i, &info) != CADF_OK) {
            err = last_ffi_err("cadf_doc_get_linetype");
            return false;
        }
        const std::string_view name_sv = sv_from_cadf(info.name);
        if (name_sv.empty()) {
            continue;
        }
        const auto name_w = utf8_to_achar(name_sv);

        AcDbObjectId rec_id;
        if (tbl->getAt(name_w.c_str(), rec_id) == Acad::eOk && !rec_id.isNull()) {
            tables.linetypes[info.id] = rec_id;
            if (!iequals_ascii(name_sv, "ByLayer") && !iequals_ascii(name_sv, "ByBlock")) {
                AcDbObjectPointer<AcDbLinetypeTableRecord> rec(rec_id, AcDb::kForWrite);
                if (rec.openStatus() == Acad::eOk) {
                    const auto desc_w = utf8_to_achar(sv_from_cadf(info.description));
                    rec->setComments(desc_w.c_str());
                    if (!iequals_ascii(name_sv, "Continuous") &&
                        info.dashes_len > 0 && info.dashes_ptr != nullptr) {
                        rec->setNumDashes(static_cast<int>(info.dashes_len));
                        double total_len = 0.0;
                        for (std::size_t d = 0; d < info.dashes_len; ++d) {
                            total_len += std::fabs(info.dashes_ptr[d]);
                            rec->setDashLengthAt(static_cast<int>(d), info.dashes_ptr[d]);
                        }
                        rec->setPatternLength(total_len);
                    }
                }
            }
            continue;
        }

        if (!tbl->isWriteEnabled() && tbl->upgradeOpen() != Acad::eOk) {
            err = "failed to upgrade AcDbLinetypeTable for write";
            return false;
        }
        auto* rec = new AcDbLinetypeTableRecord();
        rec->setName(name_w.c_str());
        const auto desc_w = utf8_to_achar(sv_from_cadf(info.description));
        rec->setComments(desc_w.c_str());
        if (info.dashes_len > 0 && info.dashes_ptr != nullptr) {
            rec->setNumDashes(static_cast<int>(info.dashes_len));
            double total_len = 0.0;
            for (std::size_t d = 0; d < info.dashes_len; ++d) {
                total_len += std::fabs(info.dashes_ptr[d]);
                rec->setDashLengthAt(static_cast<int>(d), info.dashes_ptr[d]);
            }
            rec->setPatternLength(total_len);
        }
        if (tbl->add(rec_id, rec) != Acad::eOk) {
            delete rec;
            continue;
        }
        rec->close();
        tables.linetypes[info.id] = rec_id;
    }
    return true;
}

bool upsert_text_styles(AcDbDatabase* db, const CadfDoc* doc, ImportTables& tables, std::string& err) {
    AcDbTextStyleTable* raw_tbl = nullptr;
    if (db->getTextStyleTable(raw_tbl, AcDb::kForRead) != Acad::eOk || raw_tbl == nullptr) {
        err = "failed to open AcDbTextStyleTable";
        return false;
    }
    AcDbObjectPointer<AcDbTextStyleTable> tbl;
    tbl.acquire(raw_tbl);

    const auto std_w = utf8_to_achar("Standard");
    tbl->getAt(std_w.c_str(), tables.default_text_style_id);

    const std::size_t count = cadf_doc_text_style_count(doc);
    for (std::size_t i = 0; i < count; ++i) {
        CadfTextStyleInfo info{};
        if (cadf_doc_get_text_style(doc, i, &info) != CADF_OK) {
            err = last_ffi_err("cadf_doc_get_text_style");
            return false;
        }
        const std::string_view name_sv = sv_from_cadf(info.name);
        if (name_sv.empty()) {
            continue;
        }
        const auto name_w = utf8_to_achar(name_sv);
        const auto font_w = utf8_to_achar(sv_from_cadf(info.font));

        AcDbObjectId rec_id;
        if (tbl->getAt(name_w.c_str(), rec_id) == Acad::eOk && !rec_id.isNull()) {
            AcDbObjectPointer<AcDbTextStyleTableRecord> rec(rec_id, AcDb::kForWrite);
            if (rec.openStatus() == Acad::eOk) {
                if (!font_w.empty()) {
                    rec->setFileName(font_w.c_str());
                }
                rec->setTextSize(info.fixed_height >= 0.0 ? info.fixed_height : 0.0);
                rec->setXScale(info.width_factor > 0.0 ? info.width_factor : 1.0);
                rec->setObliquingAngle(info.oblique_angle);
            }
            tables.text_styles[info.id] = rec_id;
            continue;
        }

        if (!tbl->isWriteEnabled() && tbl->upgradeOpen() != Acad::eOk) {
            err = "failed to upgrade AcDbTextStyleTable for write";
            return false;
        }
        auto* rec = new AcDbTextStyleTableRecord();
        rec->setName(name_w.c_str());
        if (!font_w.empty()) {
            rec->setFileName(font_w.c_str());
        }
        rec->setTextSize(info.fixed_height >= 0.0 ? info.fixed_height : 0.0);
        rec->setXScale(info.width_factor > 0.0 ? info.width_factor : 1.0);
        rec->setObliquingAngle(info.oblique_angle);
        if (tbl->add(rec_id, rec) != Acad::eOk) {
            delete rec;
            continue;
        }
        rec->close();
        tables.text_styles[info.id] = rec_id;
    }
    return true;
}

bool upsert_layers(AcDbDatabase* db, const CadfDoc* doc, ImportTables& tables, std::string& err) {
    AcDbLayerTable* raw_tbl = nullptr;
    if (db->getLayerTable(raw_tbl, AcDb::kForRead) != Acad::eOk || raw_tbl == nullptr) {
        err = "failed to open AcDbLayerTable";
        return false;
    }
    AcDbObjectPointer<AcDbLayerTable> tbl;
    tbl.acquire(raw_tbl);

    const auto zero_w = utf8_to_achar("0");
    tbl->getAt(zero_w.c_str(), tables.default_layer_id);

    // Keep all layers unlocked and thawed during entity import; `finalize_layer_flags`
    // applies incoming CADF frozen/locked/off flags after all entities are appended.
    auto configure_layer = [&](AcDbLayerTableRecord* rec, const CadfLayerInfo& info) {
        rec->setColor(to_accm_color(info.color));
        auto lt_it = tables.linetypes.find(info.linetype_id);
        if (lt_it != tables.linetypes.end() && !lt_it->second.isNull()) {
            rec->setLinetypeObjectId(lt_it->second);
        }
        rec->setLineWeight(to_acdb_lineweight(info.lineweight));
        rec->setIsLocked(false);
        if (rec->isFrozen()) {
            rec->setIsFrozen(false);
        }
        rec->setIsPlottable((info.flags & CADF_LAYER_FLAG_PLOTTABLE) != 0);
        stamp_layer_id(rec, info.id);
    };

    const std::size_t count = cadf_doc_layer_count(doc);
    for (std::size_t i = 0; i < count; ++i) {
        CadfLayerInfo info{};
        if (cadf_doc_get_layer(doc, i, &info) != CADF_OK) {
            err = last_ffi_err("cadf_doc_get_layer");
            return false;
        }
        const std::string_view name_sv = sv_from_cadf(info.name);
        if (name_sv.empty()) {
            continue;
        }
        const auto name_w = utf8_to_achar(name_sv);

        AcDbObjectId rec_id;
        if (tbl->getAt(name_w.c_str(), rec_id) == Acad::eOk && !rec_id.isNull()) {
            AcDbObjectPointer<AcDbLayerTableRecord> rec(rec_id, AcDb::kForWrite);
            if (rec.openStatus() == Acad::eOk) {
                configure_layer(rec.object(), info);
            }
            tables.layers[info.id] = rec_id;
            continue;
        }

        if (!tbl->isWriteEnabled() && tbl->upgradeOpen() != Acad::eOk) {
            err = "failed to upgrade AcDbLayerTable for write";
            return false;
        }
        auto* rec = new AcDbLayerTableRecord();
        rec->setName(name_w.c_str());
        if (tbl->add(rec_id, rec) != Acad::eOk) {
            delete rec;
            continue;
        }
        configure_layer(rec, info);
        rec->close();
        tables.layers[info.id] = rec_id;
    }
    return true;
}

void finalize_layer_flags(AcDbDatabase* db, const CadfDoc* doc, const ImportTables& tables) {
    if (db == nullptr || doc == nullptr) {
        return;
    }
    const AcDbObjectId current_layer_id = db->clayer();
    const std::size_t count = cadf_doc_layer_count(doc);
    for (std::size_t i = 0; i < count; ++i) {
        CadfLayerInfo info{};
        if (cadf_doc_get_layer(doc, i, &info) != CADF_OK) {
            continue;
        }
        auto it = tables.layers.find(info.id);
        if (it == tables.layers.end() || it->second.isNull()) {
            continue;
        }
        AcDbObjectPointer<AcDbLayerTableRecord> rec(it->second, AcDb::kForWrite);
        if (rec.openStatus() != Acad::eOk) {
            continue;
        }
        rec->setIsOff((info.flags & CADF_LAYER_FLAG_OFF) != 0);
        if (it->second != current_layer_id) {
            rec->setIsFrozen((info.flags & CADF_LAYER_FLAG_FROZEN) != 0);
        }
        rec->setIsLocked((info.flags & CADF_LAYER_FLAG_LOCKED) != 0);
    }
}

void apply_dim_style_fields(AcDbDimStyleTableRecord* rec,
                            const CadfDimStyleInfo& info,
                            const ImportTables& tables) {
    auto ts_it = tables.text_styles.find(info.text_style_id);
    if (ts_it != tables.text_styles.end() && !ts_it->second.isNull()) {
        rec->setDimtxsty(ts_it->second);
    } else if (!tables.default_text_style_id.isNull()) {
        rec->setDimtxsty(tables.default_text_style_id);
    }
    if (info.has_dim_linetype_id) {
        if (auto it = tables.linetypes.find(info.dim_linetype_id);
            it != tables.linetypes.end() && !it->second.isNull()) {
            rec->setDimltype(it->second);
        }
    }
    if (info.has_ext1_linetype_id) {
        if (auto it = tables.linetypes.find(info.ext1_linetype_id);
            it != tables.linetypes.end() && !it->second.isNull()) {
            rec->setDimltex1(it->second);
        }
    }
    if (info.has_ext2_linetype_id) {
        if (auto it = tables.linetypes.find(info.ext2_linetype_id);
            it != tables.linetypes.end() && !it->second.isNull()) {
            rec->setDimltex2(it->second);
        }
    }
    if (info.has_arrow_block_1) {
        if (auto it = tables.blocks.find(info.arrow_block_1);
            it != tables.blocks.end() && !it->second.isNull()) {
            rec->setDimblk1(it->second);
        }
    }
    if (info.has_arrow_block_2) {
        if (auto it = tables.blocks.find(info.arrow_block_2);
            it != tables.blocks.end() && !it->second.isNull()) {
            rec->setDimblk2(it->second);
        }
    }
    if (info.has_leader_arrow_block) {
        if (auto it = tables.blocks.find(info.leader_arrow_block);
            it != tables.blocks.end() && !it->second.isNull()) {
            rec->setDimldrblk(it->second);
        }
    }

    if (info.text_height > 0.0) rec->setDimtxt(info.text_height);
    if (info.arrow_size >= 0.0) rec->setDimasz(info.arrow_size);
    if (info.ext_line_offset >= 0.0) rec->setDimexo(info.ext_line_offset);
    if (info.ext_line_extend >= 0.0) rec->setDimexe(info.ext_line_extend);
    rec->setDimgap(info.text_gap);
    if (info.scale_factor >= 0.0) rec->setDimscale(info.scale_factor);
    if (std::fabs(info.linear_scale) > 1e-12) rec->setDimlfac(info.linear_scale);
    if (info.tick_size >= 0.0) rec->setDimtsz(info.tick_size);
    rec->setDimcen(info.center_mark_size);
    if (info.dim_line_increment >= 0.0) rec->setDimdli(info.dim_line_increment);
    if (info.rounding >= 0.0) rec->setDimrnd(info.rounding);

    rec->setDimclrd(to_accm_color(info.dim_line_color));
    rec->setDimclre(to_accm_color(info.ext_line_color));
    rec->setDimclrt(to_accm_color(info.text_color));
    rec->setDimlwd(to_acdb_lineweight(info.dim_line_weight));
    rec->setDimlwe(to_acdb_lineweight(info.ext_line_weight));

    rec->setDimdec(static_cast<int>(info.linear_precision));
    rec->setDimadec(static_cast<int>(info.angular_precision));
    rec->setDimlunit(static_cast<int>(info.linear_unit_format));
    rec->setDimaunit(static_cast<int>(info.angular_unit_format));
    rec->setDimzin(static_cast<int>(info.zero_suppression));
    rec->setDimazin(static_cast<int>(info.angular_zero_suppression));
    if (info.decimal_separator != 0) {
        rec->setDimdsep(static_cast<ACHAR>(info.decimal_separator));
    }
    rec->setDimtad(static_cast<int>(info.text_vertical_pos));
    rec->setDimjust(static_cast<int>(info.text_horizontal_pos));
    rec->setDimtih((info.text_alignment_flags & 1u) != 0);
    rec->setDimtoh((info.text_alignment_flags & 2u) != 0);
    rec->setDimsd1((info.suppress_flags & 1u) != 0);
    rec->setDimsd2((info.suppress_flags & 2u) != 0);
    rec->setDimse1((info.suppress_flags & 4u) != 0);
    rec->setDimse2((info.suppress_flags & 8u) != 0);

    const auto pf_w = utf8_to_achar(sv_from_cadf(info.post_fix));
    rec->setDimpost(pf_w.c_str());
    rec->setDimalt(info.alt_units_enabled);
    if (info.alt_scale > 0.0) rec->setDimaltf(info.alt_scale);
    rec->setDimaltd(static_cast<int>(info.alt_precision));
    const auto apf_w = utf8_to_achar(sv_from_cadf(info.alt_post_fix));
    rec->setDimapost(apf_w.c_str());
}

void apply_dim_style_overrides_to_rec(AcDbDimStyleTableRecord* rec,
                                      const CadfDimStyleOverrides& ovr,
                                      const ImportTables& tables) {
    const std::uint64_t m = ovr.mask;
    if (m == 0 || rec == nullptr) {
        return;
    }
    if ((m & CADF_DIM_OVR_TEXT_STYLE_ID) != 0) {
        if (auto it = tables.text_styles.find(ovr.text_style_id);
            it != tables.text_styles.end() && !it->second.isNull()) {
            rec->setDimtxsty(it->second);
        }
    }
    if ((m & CADF_DIM_OVR_TEXT_HEIGHT) != 0 && ovr.text_height > 0.0) rec->setDimtxt(ovr.text_height);
    if ((m & CADF_DIM_OVR_ARROW_SIZE) != 0 && ovr.arrow_size >= 0.0) rec->setDimasz(ovr.arrow_size);
    if ((m & CADF_DIM_OVR_EXT_LINE_OFFSET) != 0 && ovr.ext_line_offset >= 0.0) rec->setDimexo(ovr.ext_line_offset);
    if ((m & CADF_DIM_OVR_EXT_LINE_EXTEND) != 0 && ovr.ext_line_extend >= 0.0) rec->setDimexe(ovr.ext_line_extend);
    if ((m & CADF_DIM_OVR_TEXT_GAP) != 0) rec->setDimgap(ovr.text_gap);
    if ((m & CADF_DIM_OVR_SCALE_FACTOR) != 0 && ovr.scale_factor >= 0.0) rec->setDimscale(ovr.scale_factor);
    if ((m & CADF_DIM_OVR_LINEAR_SCALE) != 0 && std::fabs(ovr.linear_scale) > 1e-12) rec->setDimlfac(ovr.linear_scale);
    if ((m & CADF_DIM_OVR_TICK_SIZE) != 0 && ovr.tick_size >= 0.0) rec->setDimtsz(ovr.tick_size);
    if ((m & CADF_DIM_OVR_CENTER_MARK_SIZE) != 0) rec->setDimcen(ovr.center_mark_size);
    if ((m & CADF_DIM_OVR_DIM_LINE_COLOR) != 0) rec->setDimclrd(to_accm_color(ovr.dim_line_color));
    if ((m & CADF_DIM_OVR_EXT_LINE_COLOR) != 0) rec->setDimclre(to_accm_color(ovr.ext_line_color));
    if ((m & CADF_DIM_OVR_TEXT_COLOR) != 0) rec->setDimclrt(to_accm_color(ovr.text_color));
    if ((m & CADF_DIM_OVR_DIM_LINE_WEIGHT) != 0) rec->setDimlwd(to_acdb_lineweight(ovr.dim_line_weight));
    if ((m & CADF_DIM_OVR_EXT_LINE_WEIGHT) != 0) rec->setDimlwe(to_acdb_lineweight(ovr.ext_line_weight));
    if ((m & CADF_DIM_OVR_LINEAR_PRECISION) != 0) rec->setDimdec(static_cast<int>(ovr.linear_precision));
    if ((m & CADF_DIM_OVR_ANGULAR_PRECISION) != 0) rec->setDimadec(static_cast<int>(ovr.angular_precision));
    if ((m & CADF_DIM_OVR_LINEAR_UNIT_FORMAT) != 0) rec->setDimlunit(static_cast<int>(ovr.linear_unit_format));
    if ((m & CADF_DIM_OVR_ANGULAR_UNIT_FORMAT) != 0) rec->setDimaunit(static_cast<int>(ovr.angular_unit_format));
    if ((m & CADF_DIM_OVR_ZERO_SUPPRESSION) != 0) rec->setDimzin(static_cast<int>(ovr.zero_suppression));
    if ((m & CADF_DIM_OVR_ANGULAR_ZERO_SUPPRESSION) != 0) rec->setDimazin(static_cast<int>(ovr.angular_zero_suppression));
    if ((m & CADF_DIM_OVR_DECIMAL_SEPARATOR) != 0 && ovr.decimal_separator != 0) {
        rec->setDimdsep(static_cast<ACHAR>(ovr.decimal_separator));
    }
    if ((m & CADF_DIM_OVR_TEXT_VERTICAL_POS) != 0) rec->setDimtad(static_cast<int>(ovr.text_vertical_pos));
    if ((m & CADF_DIM_OVR_TEXT_HORIZONTAL_POS) != 0) rec->setDimjust(static_cast<int>(ovr.text_horizontal_pos));
    if ((m & CADF_DIM_OVR_TEXT_ALIGNMENT_FLAGS) != 0) {
        rec->setDimtih((ovr.text_alignment_flags & 1u) != 0);
        rec->setDimtoh((ovr.text_alignment_flags & 2u) != 0);
    }
    if ((m & CADF_DIM_OVR_SUPPRESS_FLAGS) != 0) {
        rec->setDimsd1((ovr.suppress_flags & 1u) != 0);
        rec->setDimsd2((ovr.suppress_flags & 2u) != 0);
        rec->setDimse1((ovr.suppress_flags & 4u) != 0);
        rec->setDimse2((ovr.suppress_flags & 8u) != 0);
    }
    if ((m & CADF_DIM_OVR_POST_FIX) != 0) {
        const auto pf_w = utf8_to_achar(sv_from_cadf(ovr.post_fix));
        rec->setDimpost(pf_w.c_str());
    }
    if ((m & CADF_DIM_OVR_ARROW_BLOCK_1) != 0 && ovr.has_arrow_block_1) {
        if (auto it = tables.blocks.find(ovr.arrow_block_1);
            it != tables.blocks.end() && !it->second.isNull()) {
            rec->setDimblk1(it->second);
        }
    }
    if ((m & CADF_DIM_OVR_ARROW_BLOCK_2) != 0 && ovr.has_arrow_block_2) {
        if (auto it = tables.blocks.find(ovr.arrow_block_2);
            it != tables.blocks.end() && !it->second.isNull()) {
            rec->setDimblk2(it->second);
        }
    }
    if ((m & CADF_DIM_OVR_DIM_LINETYPE_ID) != 0 && ovr.has_dim_linetype_id) {
        if (auto it = tables.linetypes.find(ovr.dim_linetype_id);
            it != tables.linetypes.end() && !it->second.isNull()) {
            rec->setDimltype(it->second);
        }
    }
    if ((m & CADF_DIM_OVR_EXT1_LINETYPE_ID) != 0 && ovr.has_ext1_linetype_id) {
        if (auto it = tables.linetypes.find(ovr.ext1_linetype_id);
            it != tables.linetypes.end() && !it->second.isNull()) {
            rec->setDimltex1(it->second);
        }
    }
    if ((m & CADF_DIM_OVR_EXT2_LINETYPE_ID) != 0 && ovr.has_ext2_linetype_id) {
        if (auto it = tables.linetypes.find(ovr.ext2_linetype_id);
            it != tables.linetypes.end() && !it->second.isNull()) {
            rec->setDimltex2(it->second);
        }
    }
}

bool create_block_shells(AcDbDatabase* db,
                         const CadfDoc* doc,
                         ImportTables& tables,
                         std::string& err) {
    const std::size_t blk_count = cadf_doc_block_def_count(doc);
    if (blk_count == 0) {
        return true;
    }

    AcDbBlockTable* raw_bt = nullptr;
    if (db->getBlockTable(raw_bt, AcDb::kForRead) != Acad::eOk || raw_bt == nullptr) {
        err = "failed to open AcDbBlockTable";
        return false;
    }
    AcDbObjectPointer<AcDbBlockTable> bt;
    bt.acquire(raw_bt);

    for (std::size_t i = 0; i < blk_count; ++i) {
        CadfBlockDefInfo info{};
        if (cadf_doc_get_block_def(doc, i, &info) != CADF_OK) {
            err = last_ffi_err("cadf_doc_get_block_def");
            return false;
        }
        const std::string_view name_sv = sv_from_cadf(info.name);
        if (name_sv.empty()) {
            continue;
        }
        const auto name_w = utf8_to_achar(name_sv);

        AcDbObjectId btr_id;
        if (bt->getAt(name_w.c_str(), btr_id) != Acad::eOk || btr_id.isNull()) {
            if (!bt->isWriteEnabled() && bt->upgradeOpen() != Acad::eOk) {
                err = "failed to upgrade AcDbBlockTable for write";
                return false;
            }
            auto* btr = new AcDbBlockTableRecord();
            btr->setName(name_w.c_str());
            btr->setOrigin(
                AcGePoint3d(info.base_point[0], info.base_point[1], info.base_point[2]));
            if (bt->add(btr_id, btr) != Acad::eOk) {
                delete btr;
                err = "failed to add block shell: " + std::string(name_sv);
                return false;
            }
            btr->close();
        }
        tables.blocks[info.id] = btr_id;
    }
    return true;
}

bool upsert_dim_styles(AcDbDatabase* db,
                       const CadfDoc* doc,
                       ImportTables& tables,
                       std::string& err) {
    AcDbDimStyleTable* raw_tbl = nullptr;
    if (db->getDimStyleTable(raw_tbl, AcDb::kForRead) != Acad::eOk || raw_tbl == nullptr) {
        err = "failed to open AcDbDimStyleTable";
        return false;
    }
    AcDbObjectPointer<AcDbDimStyleTable> tbl;
    tbl.acquire(raw_tbl);

    const auto std_w = utf8_to_achar("Standard");
    tbl->getAt(std_w.c_str(), tables.default_dim_style_id);
    if (tables.default_dim_style_id.isNull()) {
        tables.default_dim_style_id = db->dimstyle();
    }

    const std::size_t count = cadf_doc_dim_style_count(doc);
    for (std::size_t i = 0; i < count; ++i) {
        CadfDimStyleInfo info{};
        info.struct_size = sizeof(CadfDimStyleInfo);
        if (cadf_doc_get_dim_style(doc, i, &info) != CADF_OK) {
            err = last_ffi_err("cadf_doc_get_dim_style");
            return false;
        }
        const std::string_view name_sv = sv_from_cadf(info.name);
        if (name_sv.empty()) {
            continue;
        }
        const auto name_w = utf8_to_achar(name_sv);

        AcDbObjectId rec_id;
        if (tbl->getAt(name_w.c_str(), rec_id) == Acad::eOk && !rec_id.isNull()) {
            AcDbObjectPointer<AcDbDimStyleTableRecord> rec(rec_id, AcDb::kForWrite);
            if (rec.openStatus() == Acad::eOk) {
                apply_dim_style_fields(rec.object(), info, tables);
            }
            tables.dim_styles[info.id] = rec_id;
            continue;
        }

        if (!tbl->isWriteEnabled() && tbl->upgradeOpen() != Acad::eOk) {
            err = "failed to upgrade AcDbDimStyleTable for write";
            return false;
        }
        auto* rec = new AcDbDimStyleTableRecord();
        rec->setName(name_w.c_str());
        apply_dim_style_fields(rec, info, tables);
        if (tbl->add(rec_id, rec) != Acad::eOk) {
            delete rec;
            continue;
        }
        rec->close();
        tables.dim_styles[info.id] = rec_id;
    }
    return true;
}

void apply_mleader_style_fields(AcDbMLeaderStyle* rec,
                                const CadfMLeaderStyleInfo& info,
                                const ImportTables& tables) {
    auto ts_it = tables.text_styles.find(info.text_style_id);
    if (ts_it != tables.text_styles.end() && !ts_it->second.isNull()) {
        rec->setTextStyleId(ts_it->second);
    } else if (!tables.default_text_style_id.isNull()) {
        rec->setTextStyleId(tables.default_text_style_id);
    }
    if (info.has_arrow_block_id) {
        if (auto it = tables.blocks.find(info.arrow_block_id);
            it != tables.blocks.end() && !it->second.isNull()) {
            rec->setArrowSymbolId(it->second);
        }
    }
    if (info.has_content_block_id) {
        if (auto it = tables.blocks.find(info.content_block_id);
            it != tables.blocks.end() && !it->second.isNull()) {
            rec->setBlockId(it->second);
        }
    }
    if (info.has_leader_linetype_id) {
        if (auto it = tables.linetypes.find(info.leader_linetype_id);
            it != tables.linetypes.end() && !it->second.isNull()) {
            rec->setLeaderLineTypeId(it->second);
        }
    }
    rec->setLeaderLineColor(to_accm_color(info.leader_color));
    rec->setTextColor(to_accm_color(info.text_color));
    mleader_style_set_lineweight(rec, to_acdb_lineweight(info.leader_lineweight));
    switch (info.leader_type) {
        case 0: rec->setLeaderLineType(AcDbMLeaderStyle::kInVisibleLeader); break;
        case 2: rec->setLeaderLineType(AcDbMLeaderStyle::kSplineLeader); break;
        case 1:
        default: rec->setLeaderLineType(AcDbMLeaderStyle::kStraightLeader); break;
    }
    switch (info.content_type) {
        case 0: rec->setContentType(AcDbMLeaderStyle::kNoneContent); break;
        case 1: rec->setContentType(AcDbMLeaderStyle::kBlockContent); break;
        case 2:
        default: rec->setContentType(AcDbMLeaderStyle::kMTextContent); break;
    }
    if (info.arrow_size >= 0.0) rec->setArrowSize(info.arrow_size);
    if (info.text_height > 0.0) rec->setTextHeight(info.text_height);
    if (info.dogleg_length >= 0.0) rec->setDoglegLength(info.dogleg_length);
    if (info.landing_gap >= 0.0) rec->setLandingGap(info.landing_gap);
    rec->setEnableLanding(info.enable_landing);
    rec->setEnableDogleg(info.enable_dogleg);
    if (info.scale > 0.0) rec->setScale(info.scale);
}

bool upsert_mleader_styles(AcDbDatabase* db,
                           const CadfDoc* doc,
                           ImportTables& tables,
                           std::string& err) {
    AcDbObjectId dict_id;
    {
        AcDbDictionary* raw_nod = nullptr;
        if (db->getNamedObjectsDictionary(raw_nod, AcDb::kForRead) == Acad::eOk &&
            raw_nod != nullptr) {
            AcDbObjectPointer<AcDbDictionary> nod;
            nod.acquire(raw_nod);
            nod->getAt(ACRX_T("ACAD_MLEADERSTYLE"), dict_id);
        }
    }
    if (!dict_id.isNull()) {
        AcDbObjectPointer<AcDbDictionary> dict(dict_id, AcDb::kForRead);
        if (dict.openStatus() == Acad::eOk) {
            const auto std_w = utf8_to_achar("Standard");
            dict->getAt(std_w.c_str(), tables.default_mleader_style_id);
        }
    }

    const std::size_t count = cadf_doc_mleader_style_count(doc);
    for (std::size_t i = 0; i < count; ++i) {
        CadfMLeaderStyleInfo info{};
        info.struct_size = sizeof(CadfMLeaderStyleInfo);
        if (cadf_doc_get_mleader_style(doc, i, &info) != CADF_OK) {
            err = last_ffi_err("cadf_doc_get_mleader_style");
            return false;
        }
        const std::string_view name_sv = sv_from_cadf(info.name);
        if (name_sv.empty()) {
            continue;
        }
        const auto name_w = utf8_to_achar(name_sv);

        AcDbObjectId rec_id;
        if (!dict_id.isNull()) {
            AcDbObjectPointer<AcDbDictionary> dict(dict_id, AcDb::kForRead);
            if (dict.openStatus() == Acad::eOk) {
                dict->getAt(name_w.c_str(), rec_id);
            }
        }
        if (!rec_id.isNull()) {
            AcDbObjectPointer<AcDbMLeaderStyle> rec(rec_id, AcDb::kForWrite);
            if (rec.openStatus() == Acad::eOk) {
                apply_mleader_style_fields(rec.object(), info, tables);
            }
            tables.mleader_styles[info.id] = rec_id;
            continue;
        }

        auto* rec = new AcDbMLeaderStyle();
        rec->setName(name_w.c_str());
        apply_mleader_style_fields(rec, info, tables);
        if (rec->postMLeaderStyleToDb(db, name_w.c_str(), rec_id) != Acad::eOk) {
            delete rec;
            continue;
        }
        rec->close();
        tables.mleader_styles[info.id] = rec_id;
    }
    return true;
}

void apply_table_style_fields(AcDbTableStyle* rec,
                              const CadfTableStyleInfo& info,
                              const ImportTables& tables) {
    auto ts_it = tables.text_styles.find(info.text_style_id);
    if (ts_it != tables.text_styles.end() && !ts_it->second.isNull()) {
        rec->setTextStyle(ts_it->second, AcDb::kAllRows);
    } else if (!tables.default_text_style_id.isNull()) {
        rec->setTextStyle(tables.default_text_style_id, AcDb::kAllRows);
    }
    rec->setFlowDirection(info.flow_direction == 1 ? AcDb::kBtoT : AcDb::kTtoB);
    if (info.horizontal_cell_margin >= 0.0) rec->setHorzCellMargin(info.horizontal_cell_margin);
    if (info.vertical_cell_margin >= 0.0) rec->setVertCellMargin(info.vertical_cell_margin);
    rec->suppressTitleRow(info.title_suppressed);
    rec->suppressHeaderRow(info.header_suppressed);
    if (info.title_text_height > 0.0) rec->setTextHeight(info.title_text_height, AcDb::kTitleRow);
    if (info.header_text_height > 0.0) rec->setTextHeight(info.header_text_height, AcDb::kHeaderRow);
    if (info.data_text_height > 0.0) rec->setTextHeight(info.data_text_height, AcDb::kDataRow);
    table_style_set_grid_color(rec, to_accm_color(info.grid_color));
    rec->setColor(to_accm_color(info.text_color), AcDb::kAllRows);
    if (info.has_fill_color) {
        rec->setBackgroundColorNone(false, AcDb::kAllRows);
        rec->setBackgroundColor(to_accm_color(info.fill_color), AcDb::kAllRows);
    } else {
        rec->setBackgroundColorNone(true, AcDb::kAllRows);
    }
}

bool upsert_table_styles(AcDbDatabase* db,
                         const CadfDoc* doc,
                         ImportTables& tables,
                         std::string& err) {
    const AcDbObjectId dict_id = db->tableStyleDictionaryId();
    if (!dict_id.isNull()) {
        AcDbObjectPointer<AcDbDictionary> dict(dict_id, AcDb::kForRead);
        if (dict.openStatus() == Acad::eOk) {
            const auto std_w = utf8_to_achar("Standard");
            dict->getAt(std_w.c_str(), tables.default_table_style_id);
        }
    }

    const std::size_t count = cadf_doc_table_style_count(doc);
    for (std::size_t i = 0; i < count; ++i) {
        CadfTableStyleInfo info{};
        info.struct_size = sizeof(CadfTableStyleInfo);
        if (cadf_doc_get_table_style(doc, i, &info) != CADF_OK) {
            err = last_ffi_err("cadf_doc_get_table_style");
            return false;
        }
        const std::string_view name_sv = sv_from_cadf(info.name);
        if (name_sv.empty()) {
            continue;
        }
        const auto name_w = utf8_to_achar(name_sv);

        AcDbObjectId rec_id;
        if (!dict_id.isNull()) {
            AcDbObjectPointer<AcDbDictionary> dict(dict_id, AcDb::kForRead);
            if (dict.openStatus() == Acad::eOk) {
                dict->getAt(name_w.c_str(), rec_id);
            }
        }
        if (!rec_id.isNull()) {
            AcDbObjectPointer<AcDbTableStyle> rec(rec_id, AcDb::kForWrite);
            if (rec.openStatus() == Acad::eOk) {
                apply_table_style_fields(rec.object(), info, tables);
            }
            tables.table_styles[info.id] = rec_id;
            continue;
        }

        auto* rec = new AcDbTableStyle();
        if (rec->postTableStyleToDb(db, name_w.c_str(), rec_id) != Acad::eOk) {
            delete rec;
            continue;
        }
        rec->close();
        {
            AcDbObjectPointer<AcDbTableStyle> posted(rec_id, AcDb::kForWrite);
            if (posted.openStatus() == Acad::eOk) {
                apply_table_style_fields(posted.object(), info, tables);
            }
        }
        tables.table_styles[info.id] = rec_id;
    }
    return true;
}

struct PendingViewportPostLink {
    AcDbObjectId vp_oid;
    std::uint8_t clip_kind = CADF_VIEWPORT_CLIP_NONE;
    std::uint64_t clip_entity_id = 0;
    std::vector<std::array<double, 2>> clip_vertices;
    std::vector<CadfBulgeEntry> clip_bulges;
    std::vector<CadfViewportLayerOverride> layer_overrides;
};

struct PendingLeaderPostLink {
    AcDbObjectId leader_oid;
    bool has_annotation_ref = false;
    std::uint64_t annotation_ref = 0;
    CadfDimStyleOverrides overrides{};
    std::string ovr_post_fix;
};

struct PendingDimOvrPostLink {
    AcDbObjectId dim_oid;
    AcDbObjectId dim_style_oid;
    CadfDimStyleOverrides overrides{};
    std::string ovr_post_fix;
};

struct SpaceV02Batches {
    const CadfDimensionBatch* dims = nullptr;
    const CadfViewportBatch* vps = nullptr;
    const CadfRayBatch* rays = nullptr;
    const CadfXLineBatch* xlines = nullptr;
    const CadfLeaderBatch* leaders = nullptr;
    const CadfMLeaderBatch* mleaders = nullptr;
    const CadfTableBatch* tables = nullptr;
};

AcDbEntity* create_entity_from_batch(const CadfReadBatchView& batch,
                                     const SpaceV02Batches& v02,
                                     std::uint8_t kind,
                                     std::uint32_t idx,
                                     const ImportTables& tables,
                                     CadfCommonProps& out_cp,
                                     PendingViewportPostLink* out_vp_link,
                                     PendingLeaderPostLink* out_ldr_link,
                                     PendingDimOvrPostLink* out_dim_ovr) {
    switch (kind) {
        case CADF_ENTITY_KIND_POINT: {
            out_cp = batch.points.common[idx];
            const auto& p = batch.points.positions[idx];
            return new AcDbPoint(AcGePoint3d(p[0], p[1], p[2]));
        }
        case CADF_ENTITY_KIND_LINE: {
            out_cp = batch.lines.common[idx];
            const auto& s = batch.lines.starts[idx];
            const auto& e = batch.lines.ends[idx];
            return new AcDbLine(AcGePoint3d(s[0], s[1], s[2]), AcGePoint3d(e[0], e[1], e[2]));
        }
        case CADF_ENTITY_KIND_CIRCLE: {
            out_cp = batch.circles.common[idx];
            const auto& c = batch.circles.centers[idx];
            const AcGeVector3d normal =
                read_normal(batch.circles.has_extrusion, batch.circles.extrusions, idx);
            return new AcDbCircle(AcGePoint3d(c[0], c[1], c[2]), normal, batch.circles.radii[idx]);
        }
        case CADF_ENTITY_KIND_ARC: {
            out_cp = batch.arcs.common[idx];
            const auto& c = batch.arcs.centers[idx];
            const AcGeVector3d normal =
                read_normal(batch.arcs.has_extrusion, batch.arcs.extrusions, idx);
            return new AcDbArc(AcGePoint3d(c[0], c[1], c[2]),
                               normal,
                               batch.arcs.radii[idx],
                               batch.arcs.start_angles[idx],
                               batch.arcs.end_angles[idx]);
        }
        case CADF_ENTITY_KIND_ELLIPSE: {
            out_cp = batch.ellipses.common[idx];
            const auto& c = batch.ellipses.centers[idx];
            const auto& m = batch.ellipses.major_axes[idx];
            const AcGeVector3d normal =
                read_normal(batch.ellipses.has_extrusion, batch.ellipses.extrusions, idx);
            AcGeVector3d major(m[0], m[1], m[2]);
            if (major.length() < 1e-12) {
                major = AcGeVector3d::kXAxis;
            }
            // Ensure major axis is orthogonal to unit normal.
            major -= normal * major.dotProduct(normal);
            if (major.length() < 1e-12) {
                major = normal.perpVector();
            }
            double ratio = batch.ellipses.minor_ratios[idx];
            if (ratio <= 0.0 || ratio > 1.0) {
                ratio = std::clamp(ratio, 1e-6, 1.0);
            }
            return new AcDbEllipse(AcGePoint3d(c[0], c[1], c[2]),
                                   normal,
                                   major,
                                   ratio,
                                   batch.ellipses.start_params[idx],
                                   batch.ellipses.end_params[idx]);
        }
        case CADF_ENTITY_KIND_POLYLINE3D: {
            out_cp = batch.polylines3d.common[idx];
            const std::uint32_t v0 = batch.polylines3d.vertex_offsets[idx];
            const std::uint32_t v1 = batch.polylines3d.vertex_offsets[idx + 1];
            AcGePoint3dArray pts;
            pts.setLogicalLength(static_cast<int>(v1 - v0));
            for (std::uint32_t vi = v0; vi < v1; ++vi) {
                const auto& p = batch.polylines3d.vertices[vi];
                pts[static_cast<int>(vi - v0)] = AcGePoint3d(p[0], p[1], p[2]);
            }
            return new AcDb3dPolyline(AcDb::k3dSimplePoly,
                                      pts,
                                      batch.polylines3d.closed[idx] ? Adesk::kTrue : Adesk::kFalse);
        }
        case CADF_ENTITY_KIND_LWPOLYLINE: {
            out_cp = batch.lwpolylines.common[idx];
            const std::uint32_t v0 = batch.lwpolylines.vertex_offsets[idx];
            const std::uint32_t v1 = batch.lwpolylines.vertex_offsets[idx + 1];
            const std::uint32_t nverts = v1 - v0;

            const std::uint32_t b0 =
                (batch.lwpolylines.bulge_offsets != nullptr && batch.lwpolylines.bulges != nullptr)
                    ? batch.lwpolylines.bulge_offsets[idx]
                    : 0;
            const std::uint32_t b1 =
                (batch.lwpolylines.bulge_offsets != nullptr && batch.lwpolylines.bulges != nullptr)
                    ? batch.lwpolylines.bulge_offsets[idx + 1]
                    : 0;
            const std::uint32_t w0 =
                (batch.lwpolylines.width_offsets != nullptr && batch.lwpolylines.widths != nullptr)
                    ? batch.lwpolylines.width_offsets[idx]
                    : 0;
            const std::uint32_t w1 =
                (batch.lwpolylines.width_offsets != nullptr && batch.lwpolylines.widths != nullptr)
                    ? batch.lwpolylines.width_offsets[idx + 1]
                    : 0;

            auto* pl = new AcDbPolyline(static_cast<unsigned int>(nverts));
            pl->setNormal(
                read_normal(batch.lwpolylines.has_extrusion, batch.lwpolylines.extrusions, idx));
            pl->setElevation(batch.lwpolylines.elevations[idx]);

            if (b0 == b1 && w0 == w1) {
                for (std::uint32_t k = 0; k < nverts; ++k) {
                    const auto& pt = batch.lwpolylines.vertices[v0 + k];
                    pl->addVertexAt(k, AcGePoint2d(pt[0], pt[1]), 0.0, 0.0, 0.0);
                }
            } else {
                std::vector<double> bulges(nverts, 0.0);
                std::vector<double> swidths(nverts, 0.0);
                std::vector<double> ewidths(nverts, 0.0);
                for (std::uint32_t bi = b0; bi < b1; ++bi) {
                    const auto& b = batch.lwpolylines.bulges[bi];
                    if (b.vertex_index < nverts) {
                        bulges[b.vertex_index] = b.bulge;
                    }
                }
                for (std::uint32_t wi = w0; wi < w1; ++wi) {
                    const auto& w = batch.lwpolylines.widths[wi];
                    if (w.vertex_index < nverts) {
                        swidths[w.vertex_index] = w.start_width;
                        ewidths[w.vertex_index] = w.end_width;
                    }
                }
                for (std::uint32_t k = 0; k < nverts; ++k) {
                    const auto& pt = batch.lwpolylines.vertices[v0 + k];
                    pl->addVertexAt(k,
                                    AcGePoint2d(pt[0], pt[1]),
                                    bulges[k],
                                    swidths[k],
                                    ewidths[k]);
                }
            }
            pl->setClosed(batch.lwpolylines.closed[idx] ? Adesk::kTrue : Adesk::kFalse);
            return pl;
        }
        case CADF_ENTITY_KIND_SPLINE: {
            out_cp = batch.splines.common[idx];
            const int degree = static_cast<int>(batch.splines.degrees[idx]);
            const Adesk::Boolean closed =
                batch.splines.closed[idx] ? Adesk::kTrue : Adesk::kFalse;

            const std::uint32_t c0 = batch.splines.control_point_offsets[idx];
            const std::uint32_t c1 = batch.splines.control_point_offsets[idx + 1];
            AcGePoint3dArray ctrl_pts;
            ctrl_pts.setLogicalLength(static_cast<int>(c1 - c0));
            for (std::uint32_t ci = c0; ci < c1; ++ci) {
                const auto& p = batch.splines.control_points[ci];
                ctrl_pts[static_cast<int>(ci - c0)] = AcGePoint3d(p[0], p[1], p[2]);
            }

            const std::uint32_t k0 = batch.splines.knot_offsets[idx];
            const std::uint32_t k1 = batch.splines.knot_offsets[idx + 1];
            AcGeDoubleArray knots;
            knots.setLogicalLength(static_cast<int>(k1 - k0));
            for (std::uint32_t ki = k0; ki < k1; ++ki) {
                knots[static_cast<int>(ki - k0)] = batch.splines.knots[ki];
            }

            AcGeDoubleArray weights;
            Adesk::Boolean rational = Adesk::kFalse;
            if (batch.splines.weight_offsets != nullptr && batch.splines.weights != nullptr) {
                const std::uint32_t w0 = batch.splines.weight_offsets[idx];
                const std::uint32_t w1 = batch.splines.weight_offsets[idx + 1];
                if (w1 > w0) {
                    rational = Adesk::kTrue;
                    weights.setLogicalLength(static_cast<int>(w1 - w0));
                    for (std::uint32_t wi = w0; wi < w1; ++wi) {
                        weights[static_cast<int>(wi - w0)] = batch.splines.weights[wi];
                    }
                }
            }

            return new AcDbSpline(degree,
                                  rational,
                                  closed,
                                  Adesk::kFalse,
                                  ctrl_pts,
                                  knots,
                                  weights,
                                  0.0,
                                  0.0);
        }
        case CADF_ENTITY_KIND_HATCH: {
            out_cp = batch.hatches.common[idx];
            auto* hatch = new AcDbHatch();
            // CRITICAL ORDER: normal -> elevation -> associative(false) -> pattern -> loops -> evaluateHatch.
            hatch->setNormal(
                read_normal(batch.hatches.has_extrusion, batch.hatches.extrusions, idx));
            hatch->setElevation(batch.hatches.elevations[idx]);
            hatch->setAssociative(Adesk::kFalse);

            const bool is_solid = batch.hatches.solid[idx];
            const std::string_view pat_sv = sv_from_cadf(batch.hatches.pattern_names[idx]);
            if (is_solid) {
                hatch->setPattern(AcDbHatch::kPreDefined, ACRX_T("SOLID"));
            } else {
                const auto pat_w = utf8_to_achar(pat_sv.empty() ? "ANSI31" : pat_sv);
                if (hatch->setPattern(AcDbHatch::kPreDefined, pat_w.c_str()) != Acad::eOk) {
                    hatch->setPattern(AcDbHatch::kPreDefined, ACRX_T("ANSI31"));
                }
                hatch->setPatternAngle(batch.hatches.angles[idx]);
                const double scale = batch.hatches.scales[idx];
                hatch->setPatternScale(scale > 0.0 ? scale : 1.0);
            }

            const std::uint32_t l0 = batch.hatches.loop_offsets[idx];
            const std::uint32_t l1 = batch.hatches.loop_offsets[idx + 1];
            for (std::uint32_t li = l0; li < l1; ++li) {
                const std::uint32_t v0 = batch.hatches.loop_vertex_offsets[li];
                const std::uint32_t v1 = batch.hatches.loop_vertex_offsets[li + 1];
                const std::uint32_t nverts = v1 - v0;
                if (nverts < 2) {
                    continue;
                }
                AcGePoint2dArray pts;
                AcGeDoubleArray bulges;
                pts.setLogicalLength(static_cast<int>(nverts));
                bulges.setLogicalLength(static_cast<int>(nverts));
                for (std::uint32_t k = 0; k < nverts; ++k) {
                    const auto& pt = batch.hatches.loop_vertices[v0 + k];
                    pts[static_cast<int>(k)] = AcGePoint2d(pt[0], pt[1]);
                    bulges[static_cast<int>(k)] = 0.0;
                }
                if (batch.hatches.loop_bulge_offsets != nullptr &&
                    batch.hatches.loop_bulges != nullptr) {
                    const std::uint32_t b0 = batch.hatches.loop_bulge_offsets[li];
                    const std::uint32_t b1 = batch.hatches.loop_bulge_offsets[li + 1];
                    for (std::uint32_t bi = b0; bi < b1; ++bi) {
                        const auto& b = batch.hatches.loop_bulges[bi];
                        if (b.vertex_index < nverts) {
                            bulges[static_cast<int>(b.vertex_index)] = b.bulge;
                        }
                    }
                }
                // Close polyline loop explicitly if first != last.
                AcGeTol eq_tol;
                eq_tol.setEqualPoint(1e-12);
                if (!pts[0].isEqualTo(pts[pts.length() - 1], eq_tol)) {
                    pts.append(pts[0]);
                    bulges.append(0.0);
                }
                const Adesk::Int32 loop_type =
                    (li == l0)
                        ? (AcDbHatch::kExternal | AcDbHatch::kPolyline)
                        : (AcDbHatch::kDefault | AcDbHatch::kPolyline);
                hatch->appendLoop(loop_type, pts, bulges);
            }
            hatch->evaluateHatch();
            return hatch;
        }
        case CADF_ENTITY_KIND_TEXT: {
            out_cp = batch.texts.common[idx];
            const auto& p = batch.texts.positions[idx];
            const auto txt_w = utf8_to_achar(sv_from_cadf(batch.texts.texts[idx]));
            auto* text = new AcDbText();
            text->setNormal(read_normal(batch.texts.has_extrusion, batch.texts.extrusions, idx));
            text->setPosition(AcGePoint3d(p[0], p[1], p[2]));
            text->setHeight(batch.texts.heights[idx]);
            text->setRotation(batch.texts.rotations[idx]);

            auto st_it = tables.text_styles.find(batch.texts.style_ids[idx]);
            if (st_it != tables.text_styles.end() && !st_it->second.isNull()) {
                text->setTextStyle(st_it->second);
            } else if (!tables.default_text_style_id.isNull()) {
                text->setTextStyle(tables.default_text_style_id);
            }

            text->setTextString(txt_w.c_str());

            const std::uint8_t h_align = batch.texts.h_aligns[idx];
            const std::uint8_t v_align = batch.texts.v_aligns[idx];
            if (h_align <= 5) {
                text->setHorizontalMode(static_cast<AcDb::TextHorzMode>(h_align));
            }
            if (v_align <= 3) {
                text->setVerticalMode(static_cast<AcDb::TextVertMode>(v_align));
            }
            if ((h_align != 0 || v_align != 0) &&
                batch.texts.has_align_point != nullptr &&
                batch.texts.align_points != nullptr &&
                batch.texts.has_align_point[idx]) {
                const auto& ap = batch.texts.align_points[idx];
                text->setAlignmentPoint(AcGePoint3d(ap[0], ap[1], ap[2]));
            }
            return text;
        }
        case CADF_ENTITY_KIND_MTEXT: {
            out_cp = batch.mtexts.common[idx];
            const auto& p = batch.mtexts.positions[idx];
            const auto txt_w = utf8_to_achar(sv_from_cadf(batch.mtexts.texts[idx]));
            auto* mtext = new AcDbMText();
            mtext->setNormal(read_normal(batch.mtexts.has_extrusion, batch.mtexts.extrusions, idx));
            mtext->setLocation(AcGePoint3d(p[0], p[1], p[2]));
            mtext->setTextHeight(batch.mtexts.heights[idx]);
            mtext->setWidth(batch.mtexts.widths[idx]);
            const std::uint8_t att = batch.mtexts.attachments[idx];
            if (att >= 1 && att <= 9) {
                mtext->setAttachment(static_cast<AcDbMText::AttachmentPoint>(att));
            }
            mtext->setRotation(batch.mtexts.rotations[idx]);
            mtext->setContents(txt_w.c_str());

            auto st_it = tables.text_styles.find(batch.mtexts.style_ids[idx]);
            if (st_it != tables.text_styles.end() && !st_it->second.isNull()) {
                mtext->setTextStyle(st_it->second);
            } else if (!tables.default_text_style_id.isNull()) {
                mtext->setTextStyle(tables.default_text_style_id);
            }
            return mtext;
        }
        case CADF_ENTITY_KIND_BLOCK_INSERT: {
            out_cp = batch.block_inserts.common[idx];
            auto blk_it = tables.blocks.find(batch.block_inserts.block_ids[idx]);
            if (blk_it == tables.blocks.end() || blk_it->second.isNull()) {
                return nullptr;
            }
            const auto& p = batch.block_inserts.positions[idx];
            const auto& sc = batch.block_inserts.scales[idx];
            const AcGePoint3d pos(p[0], p[1], p[2]);
            const AcGeVector3d normal = read_normal(
                batch.block_inserts.has_extrusion, batch.block_inserts.extrusions, idx);
            const std::uint16_t rows = batch.block_inserts.rows[idx];
            const std::uint16_t cols = batch.block_inserts.cols[idx];

            // CRITICAL ORDER: setBlockTableRecord -> setNormal FIRST -> setPosition
            // so AcDbBlockReference stores WCS position under the final OCS normal.
            AcDbBlockReference* ref = nullptr;
            if (rows > 1 || cols > 1) {
                auto* mins = new AcDbMInsertBlock();
                mins->setBlockTableRecord(blk_it->second);
                mins->setNormal(normal);
                mins->setPosition(pos);
                mins->setScaleFactors(AcGeScale3d(sc[0], sc[1], sc[2]));
                mins->setRotation(batch.block_inserts.rotations[idx]);
                mins->setColumns(cols);
                mins->setRows(rows);
                mins->setColumnSpacing(batch.block_inserts.col_spacings[idx]);
                mins->setRowSpacing(batch.block_inserts.row_spacings[idx]);
                ref = mins;
            } else {
                auto* bref = new AcDbBlockReference();
                bref->setBlockTableRecord(blk_it->second);
                bref->setNormal(normal);
                bref->setPosition(pos);
                bref->setScaleFactors(AcGeScale3d(sc[0], sc[1], sc[2]));
                bref->setRotation(batch.block_inserts.rotations[idx]);
                ref = bref;
            }
            return ref;
        }
        case CADF_ENTITY_KIND_DIMENSION: {
            if (v02.dims == nullptr || idx >= v02.dims->count) return nullptr;
            const auto& d = *v02.dims;
            out_cp = d.common[idx];

            auto pt3 = [](const double p[3]) { return AcGePoint3d(p[0], p[1], p[2]); };
            const AcGePoint3d p1 = pt3(d.p1[idx]);
            const AcGePoint3d p2 = pt3(d.p2[idx]);
            const AcGePoint3d p3 = pt3(d.p3[idx]);
            const AcGePoint3d p4 = d.p4 != nullptr ? pt3(d.p4[idx]) : AcGePoint3d::kOrigin;
            const AcGePoint3d p5 = d.p5 != nullptr ? pt3(d.p5[idx]) : AcGePoint3d::kOrigin;
            const double s1 = d.scalar1 != nullptr ? d.scalar1[idx] : 0.0;
            const double s2 = d.scalar2 != nullptr ? d.scalar2[idx] : 0.0;
            const bool kf = d.kind_flags != nullptr && d.kind_flags[idx];

            AcDbObjectId ds_oid = tables.default_dim_style_id;
            if (auto it = tables.dim_styles.find(d.dim_style_ids[idx]);
                it != tables.dim_styles.end() && !it->second.isNull()) {
                ds_oid = it->second;
            }

            std::basic_string<ACHAR> txt_w;
            const ACHAR* txt_ptr = nullptr;
            if (d.has_text_override != nullptr && d.text_overrides != nullptr &&
                d.has_text_override[idx]) {
                txt_w = utf8_to_achar(sv_from_cadf(d.text_overrides[idx]));
                txt_ptr = txt_w.c_str();
            }

            AcDbDimension* dim = nullptr;
            switch (d.kinds[idx]) {
                case CADF_DIM_KIND_LINEAR: {
                    auto* rd = new AcDbRotatedDimension(s1, p1, p2, p3, txt_ptr, ds_oid);
                    rd->setOblique(s2);
                    dim = rd;
                    break;
                }
                case CADF_DIM_KIND_ALIGNED: {
                    auto* ad = new AcDbAlignedDimension(p1, p2, p3, txt_ptr, ds_oid);
                    ad->setOblique(s2);
                    dim = ad;
                    break;
                }
                case CADF_DIM_KIND_ANGULAR: {
                    dim = new AcDb2LineAngularDimension(p1, p2, p3, p4, p5, txt_ptr, ds_oid);
                    break;
                }
                case CADF_DIM_KIND_ANGULAR_3P: {
                    dim = new AcDb3PointAngularDimension(p1, p2, p3, p4, txt_ptr, ds_oid);
                    break;
                }
                case CADF_DIM_KIND_DIAMETER: {
                    dim = new AcDbDiametricDimension(p1, p2, s1, txt_ptr, ds_oid);
                    break;
                }
                case CADF_DIM_KIND_RADIUS: {
                    dim = new AcDbRadialDimension(p1, p2, s1, txt_ptr, ds_oid);
                    break;
                }
                case CADF_DIM_KIND_ORDINATE: {
                    auto* od = new AcDbOrdinateDimension(
                        kf ? Adesk::kTrue : Adesk::kFalse, p1, p2, txt_ptr, ds_oid);
                    od->setOrigin(p3);
                    if (kf) {
                        od->useXAxis();
                    } else {
                        od->useYAxis();
                    }
                    dim = od;
                    break;
                }
                case CADF_DIM_KIND_ARC_LENGTH: {
                    auto* arcd = new AcDbArcDimension(p1, p2, p3, p4, txt_ptr, ds_oid);
                    arc_dim_set_is_partial(arcd, kf);
                    dim = arcd;
                    break;
                }
                default:
                    return nullptr;
            }

            dim->setNormal(read_normal(d.has_extrusion, d.extrusions, idx));
            if (d.has_text_midpoint != nullptr && d.text_midpoints != nullptr &&
                d.has_text_midpoint[idx]) {
                dim->useSetTextPosition();
                dim->setTextPosition(pt3(d.text_midpoints[idx]));
            } else {
                dim->useDefaultTextPosition();
            }
            if (d.text_rotations != nullptr) {
                dim->setTextRotation(d.text_rotations[idx]);
            }
            if (d.attachment_points != nullptr && d.attachment_points[idx] >= 1 &&
                d.attachment_points[idx] <= 9) {
                dim->setTextAttachment(
                    static_cast<AcDbMText::AttachmentPoint>(d.attachment_points[idx]));
            }
            if (d.has_assoc_block_id != nullptr && d.assoc_block_ids != nullptr &&
                d.has_assoc_block_id[idx]) {
                if (auto bit = tables.blocks.find(d.assoc_block_ids[idx]);
                    bit != tables.blocks.end() && !bit->second.isNull()) {
                    dim->setDimBlockId(bit->second);
                }
            }
            if (out_dim_ovr != nullptr) {
                out_dim_ovr->dim_style_oid = ds_oid;
                if (d.overrides != nullptr && d.overrides[idx].mask != 0) {
                    out_dim_ovr->overrides = d.overrides[idx];
                    if ((d.overrides[idx].mask & CADF_DIM_OVR_POST_FIX) != 0) {
                        out_dim_ovr->ovr_post_fix =
                            std::string(sv_from_cadf(d.overrides[idx].post_fix));
                    }
                }
            }
            return dim;
        }
        case CADF_ENTITY_KIND_VIEWPORT: {
            if (v02.vps == nullptr || idx >= v02.vps->count) return nullptr;
            const auto& v = *v02.vps;
            out_cp = v.common[idx];

            auto* vp = new AcDbViewport();
            const auto& c = v.centers[idx];
            vp->setCenterPoint(AcGePoint3d(c[0], c[1], c[2]));
            vp->setWidth(v.widths[idx] > 0.0 ? v.widths[idx] : 1.0);
            vp->setHeight(v.heights[idx] > 0.0 ? v.heights[idx] : 1.0);
            const auto& vc = v.view_centers[idx];
            vp->setViewCenter(AcGePoint2d(vc[0], vc[1]));
            const auto& vt = v.view_targets[idx];
            vp->setViewTarget(AcGePoint3d(vt[0], vt[1], vt[2]));
            const auto& vd = v.view_directions[idx];
            AcGeVector3d vdir(vd[0], vd[1], vd[2]);
            if (vdir.length() <= 1e-12) vdir = AcGeVector3d::kZAxis;
            vp->setViewDirection(vdir);
            vp->setViewHeight(v.view_heights[idx] > 0.0 ? v.view_heights[idx] : 1.0);
            vp->setTwistAngle(v.twist_angles[idx]);
            if (v.lens_lengths[idx] > 0.0) {
                vp->setLensLength(v.lens_lengths[idx]);
            }
            vp->setFrontClipDistance(v.front_clip_zs[idx]);
            vp->setBackClipDistance(v.back_clip_zs[idx]);

            const std::uint32_t fl = v.status_flags[idx];
            set_viewport_on(vp, (fl & CADF_VIEWPORT_FLAG_ON) != 0);
            set_viewport_locked(vp, (fl & CADF_VIEWPORT_FLAG_LOCKED) != 0);
            set_viewport_perspective(vp, (fl & CADF_VIEWPORT_FLAG_PERSPECTIVE) != 0);
            set_viewport_front_clip(vp, (fl & CADF_VIEWPORT_FLAG_FRONT_CLIP) != 0);
            set_viewport_back_clip(vp, (fl & CADF_VIEWPORT_FLAG_BACK_CLIP) != 0);
            set_viewport_ucs_follow(vp, (fl & CADF_VIEWPORT_FLAG_UCS_FOLLOW) != 0);
            set_viewport_non_rect_clip(vp, (fl & CADF_VIEWPORT_FLAG_NON_RECT_CLIP) != 0);

            if (out_vp_link != nullptr) {
                out_vp_link->clip_kind =
                    v.clip_kinds != nullptr ? v.clip_kinds[idx] : CADF_VIEWPORT_CLIP_NONE;
                if (out_vp_link->clip_kind == CADF_VIEWPORT_CLIP_ENTITY_REF &&
                    v.clip_entity_ids != nullptr) {
                    out_vp_link->clip_entity_id = v.clip_entity_ids[idx];
                } else if (out_vp_link->clip_kind == CADF_VIEWPORT_CLIP_INLINE_LOOP &&
                           v.clip_vertex_offsets != nullptr && v.clip_vertices != nullptr) {
                    const std::uint32_t cv0 = v.clip_vertex_offsets[idx];
                    const std::uint32_t cv1 = v.clip_vertex_offsets[idx + 1];
                    out_vp_link->clip_vertices.reserve(cv1 - cv0);
                    for (std::uint32_t k = cv0; k < cv1; ++k) {
                        out_vp_link->clip_vertices.push_back(
                            {v.clip_vertices[k][0], v.clip_vertices[k][1]});
                    }
                    if (v.clip_bulge_offsets != nullptr && v.clip_bulges != nullptr) {
                        const std::uint32_t cb0 = v.clip_bulge_offsets[idx];
                        const std::uint32_t cb1 = v.clip_bulge_offsets[idx + 1];
                        out_vp_link->clip_bulges.assign(v.clip_bulges + cb0, v.clip_bulges + cb1);
                    }
                }
                if (v.layer_override_offsets != nullptr && v.layer_overrides != nullptr) {
                    const std::uint32_t lo0 = v.layer_override_offsets[idx];
                    const std::uint32_t lo1 = v.layer_override_offsets[idx + 1];
                    out_vp_link->layer_overrides.assign(
                        v.layer_overrides + lo0, v.layer_overrides + lo1);
                }
            }
            return vp;
        }
        case CADF_ENTITY_KIND_RAY: {
            if (v02.rays == nullptr || idx >= v02.rays->count) return nullptr;
            out_cp = v02.rays->common[idx];
            const auto& o = v02.rays->origins[idx];
            const auto& d = v02.rays->directions[idx];
            AcGeVector3d dir(d[0], d[1], d[2]);
            if (dir.length() <= 1e-12) return nullptr;
            dir.normalize();
            auto* ray = new AcDbRay();
            ray->setBasePoint(AcGePoint3d(o[0], o[1], o[2]));
            ray->setUnitDir(dir);
            return ray;
        }
        case CADF_ENTITY_KIND_XLINE: {
            if (v02.xlines == nullptr || idx >= v02.xlines->count) return nullptr;
            out_cp = v02.xlines->common[idx];
            const auto& o = v02.xlines->origins[idx];
            const auto& d = v02.xlines->directions[idx];
            AcGeVector3d dir(d[0], d[1], d[2]);
            if (dir.length() <= 1e-12) return nullptr;
            dir.normalize();
            auto* xln = new AcDbXline();
            xln->setBasePoint(AcGePoint3d(o[0], o[1], o[2]));
            xln->setUnitDir(dir);
            return xln;
        }
        case CADF_ENTITY_KIND_LEADER: {
            if (v02.leaders == nullptr || idx >= v02.leaders->count) return nullptr;
            const auto& l = *v02.leaders;
            out_cp = l.common[idx];
            const std::uint32_t v0 = l.vertex_offsets[idx];
            const std::uint32_t v1 = l.vertex_offsets[idx + 1];
            if (v1 - v0 < 2) return nullptr;

            auto* ldr = new AcDbLeader();
            for (std::uint32_t vi = v0; vi < v1; ++vi) {
                const auto& p = l.vertices[vi];
                ldr->appendVertex(AcGePoint3d(p[0], p[1], p[2]));
            }
            AcDbObjectId ds_oid = tables.default_dim_style_id;
            if (auto it = tables.dim_styles.find(l.dim_style_ids[idx]);
                it != tables.dim_styles.end() && !it->second.isNull()) {
                ds_oid = it->second;
            }
            if (!ds_oid.isNull()) {
                ldr->setDimensionStyle(AcDbHardPointerId(ds_oid));
            }
            if (l.arrowhead_enabled[idx]) {
                ldr->enableArrowHead();
            } else {
                ldr->disableArrowHead();
            }
            if (l.spline_path[idx]) {
                ldr->setToSplineLeader();
            } else {
                ldr->setToStraightLeader();
            }
            if (out_ldr_link != nullptr) {
                if (l.has_annotation_ref != nullptr && l.annotation_refs != nullptr &&
                    l.has_annotation_ref[idx]) {
                    out_ldr_link->has_annotation_ref = true;
                    out_ldr_link->annotation_ref = l.annotation_refs[idx];
                }
                if (l.overrides != nullptr && l.overrides[idx].mask != 0) {
                    out_ldr_link->overrides = l.overrides[idx];
                    if ((l.overrides[idx].mask & CADF_DIM_OVR_POST_FIX) != 0) {
                        out_ldr_link->ovr_post_fix =
                            std::string(sv_from_cadf(l.overrides[idx].post_fix));
                    }
                }
            }
            return ldr;
        }
        case CADF_ENTITY_KIND_MLEADER: {
            if (v02.mleaders == nullptr || idx >= v02.mleaders->count) return nullptr;
            const auto& m = *v02.mleaders;
            out_cp = m.common[idx];

            auto* ml = new AcDbMLeader();
            AcDbObjectId mls_oid = tables.default_mleader_style_id;
            if (auto it = tables.mleader_styles.find(m.style_ids[idx]);
                it != tables.mleader_styles.end() && !it->second.isNull()) {
                mls_oid = it->second;
            }
            if (!mls_oid.isNull()) {
                ml->setMLeaderStyle(mls_oid);
            }
            if (m.scales[idx] > 0.0) {
                ml->setScale(m.scales[idx]);
            }
            switch (m.leader_types[idx]) {
                case 0: ml->setLeaderLineType(AcDbMLeaderStyle::kInVisibleLeader); break;
                case 2: ml->setLeaderLineType(AcDbMLeaderStyle::kSplineLeader); break;
                case 1:
                default: ml->setLeaderLineType(AcDbMLeaderStyle::kStraightLeader); break;
            }
            ml->setEnableLanding(m.enable_landing[idx]);
            ml->setEnableDogleg(m.enable_dogleg[idx]);

            const auto& ci = m.contents[idx];
            if (ci.kind == CADF_MLEADER_CONTENT_MTEXT) {
                ml->setContentType(AcDbMLeaderStyle::kMTextContent);
                auto* mt = new AcDbMText();
                mt->setLocation(AcGePoint3d(ci.position[0], ci.position[1], ci.position[2]));
                AcGeVector3d dir(ci.direction[0], ci.direction[1], ci.direction[2]);
                if (dir.length() > 1e-12) {
                    mt->setDirection(dir);
                }
                const auto txt_w = utf8_to_achar(sv_from_cadf(ci.text));
                mt->setContents(txt_w.c_str());
                if (auto st_it = tables.text_styles.find(ci.text_style_id);
                    st_it != tables.text_styles.end() && !st_it->second.isNull()) {
                    mt->setTextStyle(st_it->second);
                } else if (!tables.default_text_style_id.isNull()) {
                    mt->setTextStyle(tables.default_text_style_id);
                }
                if (ci.text_height > 0.0) mt->setTextHeight(ci.text_height);
                mt->setWidth(ci.width >= 0.0 ? ci.width : 0.0);
                mt->setRotation(ci.rotation);
                if (ci.attachment >= 1 && ci.attachment <= 9) {
                    mt->setAttachment(static_cast<AcDbMText::AttachmentPoint>(ci.attachment));
                }
                mt->setColor(to_accm_color(ci.color));
                ml->setMText(mt);
                delete mt;
            } else if (ci.kind == CADF_MLEADER_CONTENT_BLOCK) {
                auto bit = tables.blocks.find(ci.block_id);
                if (bit != tables.blocks.end() && !bit->second.isNull()) {
                    ml->setContentType(AcDbMLeaderStyle::kBlockContent);
                    ml->setBlockContentId(bit->second);
                    ml->setBlockPosition(
                        AcGePoint3d(ci.position[0], ci.position[1], ci.position[2]));
                    ml->setBlockScale(AcGeScale3d(ci.scale[0], ci.scale[1], ci.scale[2]));
                    ml->setBlockRotation(ci.rotation);
                    ml->setBlockColor(to_accm_color(ci.color));
                } else {
                    ml->setContentType(AcDbMLeaderStyle::kNoneContent);
                }
            } else {
                ml->setContentType(AcDbMLeaderStyle::kNoneContent);
            }

            if (m.cluster_offsets != nullptr && m.clusters != nullptr) {
                const std::uint32_t c0 = m.cluster_offsets[idx];
                const std::uint32_t c1 = m.cluster_offsets[idx + 1];
                for (std::uint32_t ci_idx = c0; ci_idx < c1; ++ci_idx) {
                    const auto& cl = m.clusters[ci_idx];
                    int cluster_num = 0;
                    if (ml->addLeader(cluster_num) != Acad::eOk) {
                        continue;
                    }
                    AcGeVector3d ddir(
                        cl.dogleg_vector[0], cl.dogleg_vector[1], cl.dogleg_vector[2]);
                    if (ddir.length() > 1e-12) {
                        ml->setDoglegDirection(cluster_num, ddir);
                    }
                    if (cl.dogleg_length >= 0.0) {
                        ml->setDoglegLength(cluster_num, cl.dogleg_length);
                    }
                    if (m.line_vertex_offsets != nullptr && m.line_vertices != nullptr) {
                        for (std::uint32_t li = 0; li < cl.line_count; ++li) {
                            const std::uint32_t line_i = cl.line_offset + li;
                            const std::uint32_t lv0 = m.line_vertex_offsets[line_i];
                            const std::uint32_t lv1 = m.line_vertex_offsets[line_i + 1];
                            if (lv1 <= lv0) continue;
                            int line_num = 0;
                            if (ml->addLeaderLine(cluster_num, line_num) != Acad::eOk) {
                                continue;
                            }
                            const auto& p0 = m.line_vertices[lv0];
                            ml->addFirstVertex(line_num, AcGePoint3d(p0[0], p0[1], p0[2]));
                            if (lv1 - lv0 >= 2) {
                                for (std::uint32_t vi = lv0 + 1; vi + 1 < lv1; ++vi) {
                                    const auto& pv = m.line_vertices[vi];
                                    ml->addLastVertex(
                                        line_num, AcGePoint3d(pv[0], pv[1], pv[2]));
                                }
                                const auto& plast = m.line_vertices[lv1 - 1];
                                int nv_now = 0;
                                if (ml->numVertices(line_num, nv_now) == Acad::eOk &&
                                    nv_now >= static_cast<int>(lv1 - lv0)) {
                                    ml->setLastVertex(
                                        line_num, AcGePoint3d(plast[0], plast[1], plast[2]));
                                } else {
                                    ml->addLastVertex(
                                        line_num, AcGePoint3d(plast[0], plast[1], plast[2]));
                                }
                            }
                        }
                    }
                }
            }
            return ml;
        }
        case CADF_ENTITY_KIND_TABLE: {
            if (v02.tables == nullptr || idx >= v02.tables->count) return nullptr;
            const auto& t = *v02.tables;
            out_cp = t.common[idx];
            const std::uint32_t nrows = t.rows[idx];
            const std::uint32_t ncols = t.cols[idx];
            if (nrows < 1 || ncols < 1) return nullptr;

            auto* tbl = new AcDbTable();
            tbl->suppressRegenerateTable(true);

            AcDbObjectId ts_oid = tables.default_table_style_id;
            if (auto it = tables.table_styles.find(t.style_ids[idx]);
                it != tables.table_styles.end() && !it->second.isNull()) {
                ts_oid = it->second;
            }
            if (!ts_oid.isNull()) {
                tbl->setTableStyle(ts_oid);
            }
            tbl->setNormal(read_normal(t.has_extrusion, t.extrusions, idx));
            const auto& pos = t.positions[idx];
            tbl->setPosition(AcGePoint3d(pos[0], pos[1], pos[2]));
            const auto& dir = t.directions[idx];
            AcGeVector3d vdir(dir[0], dir[1], dir[2]);
            if (vdir.length() > 1e-12) {
                tbl->setDirection(vdir);
            }
            tbl->setFlowDirection(t.flow_directions[idx] == 1 ? AcDb::kBtoT : AcDb::kTtoB);
            tbl->setSize(static_cast<int>(nrows), static_cast<int>(ncols));

            const std::uint32_t rh0 = t.row_height_offsets[idx];
            const std::uint32_t rh1 = t.row_height_offsets[idx + 1];
            for (std::uint32_t r = 0; r < nrows && (rh0 + r) < rh1; ++r) {
                if (t.row_heights[rh0 + r] > 0.0) {
                    tbl->setRowHeight(static_cast<int>(r), t.row_heights[rh0 + r]);
                }
            }
            const std::uint32_t cw0 = t.col_width_offsets[idx];
            const std::uint32_t cw1 = t.col_width_offsets[idx + 1];
            for (std::uint32_t c = 0; c < ncols && (cw0 + c) < cw1; ++c) {
                if (t.col_widths[cw0 + c] > 0.0) {
                    tbl->setColumnWidth(static_cast<int>(c), t.col_widths[cw0 + c]);
                }
            }

            if (t.merge_offsets != nullptr && t.merges != nullptr) {
                const std::uint32_t m0 = t.merge_offsets[idx];
                const std::uint32_t m1 = t.merge_offsets[idx + 1];
                for (std::uint32_t mi = m0; mi < m1; ++mi) {
                    const auto& mg = t.merges[mi];
                    tbl->mergeCells(static_cast<int>(mg.top_row),
                                    static_cast<int>(mg.bottom_row),
                                    static_cast<int>(mg.left_col),
                                    static_cast<int>(mg.right_col));
                }
            }

            if (t.cell_offsets != nullptr && t.cells != nullptr) {
                const std::uint32_t c0 = t.cell_offsets[idx];
                const std::uint32_t c1 = t.cell_offsets[idx + 1];
                for (std::uint32_t ci = c0; ci < c1; ++ci) {
                    const auto& cell = t.cells[ci];
                    const int ri = static_cast<int>(cell.row);
                    const int ci_col = static_cast<int>(cell.col);
                    if (cell.row >= nrows || cell.col >= ncols) continue;

                    if (cell.content_kind == CADF_TABLE_CELL_TEXT) {
                        const auto txt_w = utf8_to_achar(sv_from_cadf(cell.text));
                        tbl->setTextString(ri, ci_col, txt_w.c_str());
                    } else if (cell.content_kind == CADF_TABLE_CELL_BLOCK) {
                        if (auto bit = tables.blocks.find(cell.block_id);
                            bit != tables.blocks.end() && !bit->second.isNull()) {
                            tbl->setBlockTableRecordId(ri, ci_col, bit->second, cell.block_auto_fit);
                            if (!cell.block_auto_fit && cell.block_scale > 0.0) {
                                tbl->setBlockScale(ri, ci_col, cell.block_scale);
                            }
                            tbl->setBlockRotation(ri, ci_col, cell.block_rotation);
                        }
                    }

                    if (cell.has_text_style_id) {
                        if (auto st_it = tables.text_styles.find(cell.text_style_id);
                            st_it != tables.text_styles.end() && !st_it->second.isNull()) {
                            tbl->setTextStyle(ri, ci_col, st_it->second);
                        }
                    }
                    if (cell.has_text_height && cell.text_height > 0.0) {
                        tbl->setTextHeight(ri, ci_col, cell.text_height);
                    }
                    if (cell.has_text_color) {
                        tbl->setContentColor(ri, ci_col, to_accm_color(cell.text_color));
                    }
                    if (cell.has_background_color) {
                        tbl->setBackgroundColorNone(ri, ci_col, false);
                        tbl->setBackgroundColor(ri, ci_col, to_accm_color(cell.background_color));
                    }
                    if (cell.alignment >= 1 && cell.alignment <= 9) {
                        tbl->setAlignment(
                            ri, ci_col, static_cast<AcDb::CellAlignment>(cell.alignment));
                    }
                    const double rot_deg = std::fmod(cell.rotation * 57.29577951308232 + 360.0, 360.0);
                    if (rot_deg > 45.0 && rot_deg <= 135.0) {
                        tbl->setTextRotation(ri, ci_col, AcDb::kDegrees090);
                    } else if (rot_deg > 135.0 && rot_deg <= 225.0) {
                        tbl->setTextRotation(ri, ci_col, AcDb::kDegrees180);
                    } else if (rot_deg > 225.0 && rot_deg <= 315.0) {
                        tbl->setTextRotation(ri, ci_col, AcDb::kDegrees270);
                    } else {
                        tbl->setTextRotation(ri, ci_col, AcDb::kDegrees000);
                    }

                    const short edges[4] = {
                        static_cast<short>(AcDb::kTopMask),
                        static_cast<short>(AcDb::kRightMask),
                        static_cast<short>(AcDb::kBottomMask),
                        static_cast<short>(AcDb::kLeftMask),
                    };
                    for (int e = 0; e < 4; ++e) {
                        const bool vis = (cell.border_mask & (1u << e)) != 0;
                        tbl->setGridVisibility(
                            ri, ci_col, edges[e], vis ? AcDb::kVisible : AcDb::kInvisible);
                    }
                    const short all_edges = static_cast<short>(
                        AcDb::kTopMask | AcDb::kRightMask | AcDb::kBottomMask | AcDb::kLeftMask);
                    if (cell.has_border_color) {
                        tbl->setGridColor(ri, ci_col, all_edges, to_accm_color(cell.border_color));
                    }
                    if (cell.has_border_lineweight) {
                        tbl->setGridLineWeight(
                            ri, ci_col, all_edges, to_acdb_lineweight(cell.border_lineweight));
                    }
                }
            }

            tbl->suppressRegenerateTable(false);
            tbl->generateLayout();
            return tbl;
        }
        default:
            return nullptr;
    }
}

bool import_space_entities(const CadfDoc* doc,
                           std::uint32_t space_id,
                           AcDbBlockTableRecord* btr,
                           const ImportTables& tables,
                           bool preserved_existing_entities,
                           std::string& err) {
    CadfSpaceReaderGuard reader_guard;
    if (cadf_doc_read_space_begin(doc, space_id, 16384, &reader_guard.reader) != CADF_OK) {
        err = last_ffi_err("cadf_doc_read_space_begin");
        return false;
    }

    AcDbObjectIdArray ordered_ids;
    std::unordered_map<std::uint64_t, AcDbObjectId> imported_eids;
    std::vector<PendingViewportPostLink> pending_vps;
    std::vector<PendingLeaderPostLink> pending_leaders;
    std::vector<PendingDimOvrPostLink> pending_dim_ovrs;

    while (true) {
        CadfBatchGuard batch_guard;
        if (cadf_space_reader_next_batch(reader_guard.reader, &batch_guard.batch) != CADF_OK) {
            err = last_ffi_err("cadf_space_reader_next_batch");
            return false;
        }
        if (batch_guard.batch == nullptr) {
            break;
        }
        const CadfReadBatchView& batch = *batch_guard.batch;
        SpaceV02Batches v02{};
        v02.dims = cadf_read_batch_dimensions(&batch);
        v02.vps = cadf_read_batch_viewports(&batch);
        v02.rays = cadf_read_batch_rays(&batch);
        v02.xlines = cadf_read_batch_xlines(&batch);
        v02.leaders = cadf_read_batch_leaders(&batch);
        v02.mleaders = cadf_read_batch_mleaders(&batch);
        v02.tables = cadf_read_batch_tables(&batch);

        for (std::size_t i = 0; i < batch.total_count; ++i) {
            const std::uint8_t kind = batch.order_kinds[i];
            const std::uint32_t idx = batch.order_indices[i];
            CadfCommonProps cp{};
            PendingViewportPostLink vp_link{};
            PendingLeaderPostLink ldr_link{};
            PendingDimOvrPostLink dim_ovr{};

            AcDbEntity* ent = create_entity_from_batch(
                batch,
                v02,
                kind,
                idx,
                tables,
                cp,
                kind == CADF_ENTITY_KIND_VIEWPORT ? &vp_link : nullptr,
                kind == CADF_ENTITY_KIND_LEADER ? &ldr_link : nullptr,
                kind == CADF_ENTITY_KIND_DIMENSION ? &dim_ovr : nullptr);
            if (ent == nullptr) {
                continue;
            }
            apply_common_props(ent, cp, tables);
            AcDbObjectId ent_id;
            if (btr->appendAcDbEntity(ent_id, ent) != Acad::eOk) {
                delete ent;
                continue;
            }
            if (cp.entity_id != 0) {
                stamp_entity_id(ent, cp.entity_id);
                imported_eids[cp.entity_id] = ent_id;
            }
            ent->close();
            if (preserved_existing_entities) {
                ordered_ids.append(ent_id);
            }

            if (kind == CADF_ENTITY_KIND_VIEWPORT &&
                (vp_link.clip_kind != CADF_VIEWPORT_CLIP_NONE ||
                 !vp_link.layer_overrides.empty())) {
                vp_link.vp_oid = ent_id;
                pending_vps.push_back(std::move(vp_link));
            } else if (kind == CADF_ENTITY_KIND_LEADER &&
                       (ldr_link.has_annotation_ref || ldr_link.overrides.mask != 0)) {
                ldr_link.leader_oid = ent_id;
                pending_leaders.push_back(std::move(ldr_link));
            } else if (kind == CADF_ENTITY_KIND_DIMENSION) {
                dim_ovr.dim_oid = ent_id;
                pending_dim_ovrs.push_back(std::move(dim_ovr));
            }
        }
    }

    // Pass 2 post-linker: apply DimStyleOverrides, Leader annotations, and Viewport clips/overrides.
    for (auto& dlink : pending_dim_ovrs) {
        AcDbObjectPointer<AcDbDimension> dim(dlink.dim_oid, AcDb::kForWrite);
        if (dim.openStatus() != Acad::eOk) continue;
        // Reset any constructor-injected host $DIMSTYLE XDATA overrides (e.g. BricsCAD ISO-25)
        // cleanly back to the dimension's target DimStyle before applying CADF overrides.
        if (!dlink.dim_style_oid.isNull()) {
            dim->setDimensionStyle(dlink.dim_style_oid);
            dim->setDimstyleData(dlink.dim_style_oid);
        }
        if (dlink.overrides.mask != 0) {
            AcDbDimStyleTableRecord* ovr_rec = new AcDbDimStyleTableRecord();
            if (dim->getDimstyleData(ovr_rec) == Acad::eOk && ovr_rec != nullptr) {
                if ((dlink.overrides.mask & CADF_DIM_OVR_POST_FIX) != 0) {
                    dlink.overrides.post_fix = CadfStrView{
                        dlink.ovr_post_fix.empty()
                            ? nullptr
                            : reinterpret_cast<const std::uint8_t*>(dlink.ovr_post_fix.data()),
                        dlink.ovr_post_fix.size()};
                }
                apply_dim_style_overrides_to_rec(ovr_rec, dlink.overrides, tables);
                dim->setDimstyleData(ovr_rec);
            }
            delete ovr_rec;
        }
    }

    for (auto& llink : pending_leaders) {
        AcDbObjectPointer<AcDbLeader> ldr(llink.leader_oid, AcDb::kForWrite);
        if (ldr.openStatus() != Acad::eOk) continue;
        if (llink.overrides.mask != 0) {
            AcDbDimStyleTableRecord* ovr_rec = new AcDbDimStyleTableRecord();
            if (ldr->getDimstyleData(ovr_rec) == Acad::eOk && ovr_rec != nullptr) {
                if ((llink.overrides.mask & CADF_DIM_OVR_POST_FIX) != 0) {
                    llink.overrides.post_fix = CadfStrView{
                        llink.ovr_post_fix.empty()
                            ? nullptr
                            : reinterpret_cast<const std::uint8_t*>(llink.ovr_post_fix.data()),
                        llink.ovr_post_fix.size()};
                }
                apply_dim_style_overrides_to_rec(ovr_rec, llink.overrides, tables);
                ldr->setDimstyleData(ovr_rec);
            }
            delete ovr_rec;
        }
        if (llink.has_annotation_ref) {
            if (auto ait = imported_eids.find(llink.annotation_ref);
                ait != imported_eids.end() && !ait->second.isNull()) {
                ldr->attachAnnotation(ait->second);
            }
        }
    }

    for (const auto& vlink : pending_vps) {
        AcDbObjectId clip_oid;
        if (vlink.clip_kind == CADF_VIEWPORT_CLIP_ENTITY_REF) {
            if (auto cit = imported_eids.find(vlink.clip_entity_id);
                cit != imported_eids.end() && !cit->second.isNull()) {
                clip_oid = cit->second;
            }
        } else if (vlink.clip_kind == CADF_VIEWPORT_CLIP_INLINE_LOOP &&
                   vlink.clip_vertices.size() >= 3) {
            const std::uint32_t nv = static_cast<std::uint32_t>(vlink.clip_vertices.size());
            std::vector<double> bulges(nv, 0.0);
            for (const auto& b : vlink.clip_bulges) {
                if (b.vertex_index < nv) {
                    bulges[b.vertex_index] = b.bulge;
                }
            }
            auto* pl = new AcDbPolyline(static_cast<unsigned int>(nv));
            for (std::uint32_t k = 0; k < nv; ++k) {
                pl->addVertexAt(
                    k, AcGePoint2d(vlink.clip_vertices[k][0], vlink.clip_vertices[k][1]),
                    bulges[k], 0.0, 0.0);
            }
            pl->setClosed(Adesk::kTrue);
            if (!tables.default_layer_id.isNull()) {
                pl->setLayer(tables.default_layer_id);
            }
            if (btr->appendAcDbEntity(clip_oid, pl) == Acad::eOk) {
                pl->close();
            } else {
                delete pl;
                clip_oid = AcDbObjectId::kNull;
            }
        }

        AcDbObjectPointer<AcDbViewport> vp(vlink.vp_oid, AcDb::kForWrite);
        if (vp.openStatus() != Acad::eOk) continue;

        if (!clip_oid.isNull()) {
            vp->setNonRectClipEntityId(clip_oid);
            set_viewport_non_rect_clip(vp.object(), true);
        }

        AcDbObjectIdArray frozen_ids;
        for (const auto& lo : vlink.layer_overrides) {
            auto lit = tables.layers.find(lo.layer_id);
            if (lit == tables.layers.end() || lit->second.isNull()) continue;
            if (lo.frozen) {
                frozen_ids.append(lit->second);
            }
            if (lo.has_color || lo.has_linetype_id || lo.has_lineweight || lo.has_transparency) {
                AcDbObjectPointer<AcDbLayerTableRecord> lrec(lit->second, AcDb::kForWrite);
                if (lrec.openStatus() == Acad::eOk) {
                    if (lo.has_color) {
                        lrec->setColor(to_accm_color(lo.color), vlink.vp_oid);
                    }
                    if (lo.has_linetype_id) {
                        if (auto ltit = tables.linetypes.find(lo.linetype_id);
                            ltit != tables.linetypes.end() && !ltit->second.isNull()) {
                            lrec->setLinetypeObjectId(ltit->second, vlink.vp_oid);
                        }
                    }
                    if (lo.has_lineweight) {
                        lrec->setLineWeight(to_acdb_lineweight(lo.lineweight), vlink.vp_oid);
                    }
                    if (lo.has_transparency) {
                        AcCmTransparency tr;
                        tr.setAlpha(lo.transparency);
                        lrec->setTransparency(tr, vlink.vp_oid);
                    }
                }
            }
        }
        if (frozen_ids.length() > 0) {
            vp->freezeLayersInViewport(frozen_ids);
        }
    }

    if (preserved_existing_entities && ordered_ids.length() > 1) {
        AcDbSortentsTable* raw_sort = nullptr;
        if (btr->getSortentsTable(raw_sort, AcDb::kForWrite, true) == Acad::eOk &&
            raw_sort != nullptr) {
            AcDbObjectPointer<AcDbSortentsTable> sort_tbl;
            sort_tbl.acquire(raw_sort);
            sort_tbl->setRelativeDrawOrder(ordered_ids);
        }
    }
    return true;
}

bool import_blocks_topo(AcDbDatabase* db,
                        const CadfDoc* doc,
                        ImportTables& tables,
                        std::string& err) {
    const std::size_t blk_count = cadf_doc_block_def_count(doc);
    if (blk_count == 0) {
        return true;
    }

    std::unordered_map<std::uint32_t, CadfBlockDefInfo> blk_by_id;
    blk_by_id.reserve(blk_count);
    for (std::size_t i = 0; i < blk_count; ++i) {
        CadfBlockDefInfo info{};
        if (cadf_doc_get_block_def(doc, i, &info) != CADF_OK) {
            err = last_ffi_err("cadf_doc_get_block_def");
            return false;
        }
        blk_by_id[info.id] = info;
    }

    std::size_t topo_count = 0;
    if (cadf_doc_block_topo_order(doc, nullptr, 0, &topo_count) != CADF_OK) {
        err = last_ffi_err("cadf_doc_block_topo_order(count)");
        return false;
    }
    std::vector<std::uint32_t> topo_ids(topo_count);
    if (topo_count > 0) {
        if (cadf_doc_block_topo_order(doc, topo_ids.data(), topo_ids.size(), &topo_count) !=
            CADF_OK) {
            err = last_ffi_err("cadf_doc_block_topo_order");
            return false;
        }
    }

    for (std::uint32_t blk_id : topo_ids) {
        auto it = blk_by_id.find(blk_id);
        if (it == blk_by_id.end()) {
            continue;
        }
        const CadfBlockDefInfo& info = it->second;
        const std::string_view name_sv = sv_from_cadf(info.name);
        if (name_sv.empty()) {
            continue;
        }
        const auto name_w = utf8_to_achar(name_sv);

        AcDbObjectId btr_id;
        {
            AcDbBlockTable* raw_bt = nullptr;
            if (db->getBlockTable(raw_bt, AcDb::kForRead) != Acad::eOk || raw_bt == nullptr) {
                err = "failed to open AcDbBlockTable";
                return false;
            }
            AcDbObjectPointer<AcDbBlockTable> bt;
            bt.acquire(raw_bt);

            if (bt->getAt(name_w.c_str(), btr_id) != Acad::eOk || btr_id.isNull()) {
                if (!bt->isWriteEnabled() && bt->upgradeOpen() != Acad::eOk) {
                    err = "failed to upgrade AcDbBlockTable for write";
                    return false;
                }
                auto* btr = new AcDbBlockTableRecord();
                btr->setName(name_w.c_str());
                btr->setOrigin(
                    AcGePoint3d(info.base_point[0], info.base_point[1], info.base_point[2]));
                if (bt->add(btr_id, btr) != Acad::eOk) {
                    delete btr;
                    err = "failed to add block definition: " + std::string(name_sv);
                    return false;
                }
                btr->close();
            }
        }

        tables.blocks[info.id] = btr_id;

        AcDbObjectPointer<AcDbBlockTableRecord> btr(btr_id, AcDb::kForWrite);
        if (btr.openStatus() != Acad::eOk) {
            err = "failed to open block record for write: " + std::string(name_sv);
            return false;
        }
        const bool preserved = clear_btr_entities(btr.object(), false);
        btr->setOrigin(AcGePoint3d(info.base_point[0], info.base_point[1], info.base_point[2]));
        stamp_space_id(btr.object(), info.space_id);

        if (!import_space_entities(doc, info.space_id, btr.object(), tables, preserved, err)) {
            return false;
        }
    }
    return true;
}

bool import_layouts(AcDbDatabase* db,
                    const CadfDoc* doc,
                    const ImportTables& tables,
                    std::string& err) {
    AcDbObjectId ms_btr_id;
    {
        AcDbBlockTable* raw_bt = nullptr;
        if (db->getBlockTable(raw_bt, AcDb::kForRead) != Acad::eOk || raw_bt == nullptr) {
            err = "failed to open AcDbBlockTable";
            return false;
        }
        AcDbObjectPointer<AcDbBlockTable> bt;
        bt.acquire(raw_bt);
        if (bt->getAt(ACDB_MODEL_SPACE, ms_btr_id) != Acad::eOk || ms_btr_id.isNull()) {
            err = "failed to locate ACDB_MODEL_SPACE";
            return false;
        }
    }

    // Clear existing ModelSpace first.
    bool ms_preserved = false;
    {
        AcDbObjectPointer<AcDbBlockTableRecord> ms_btr(ms_btr_id, AcDb::kForWrite);
        if (ms_btr.openStatus() != Acad::eOk) {
            err = "failed to open ModelSpace for write";
            return false;
        }
        ms_preserved = clear_btr_entities(ms_btr.object(), false);
    }

    AcDbLayoutManager* layout_mgr =
        acdbHostApplicationServices() != nullptr ? acdbHostApplicationServices()->layoutManager()
                                                 : nullptr;

    const std::size_t layout_count = cadf_doc_layout_count(doc);
    bool imported_model = false;
    std::vector<std::string> incoming_paper_layouts;

    for (std::size_t i = 0; i < layout_count; ++i) {
        CadfLayoutInfo info{};
        if (cadf_doc_get_layout(doc, i, &info) != CADF_OK) {
            err = last_ffi_err("cadf_doc_get_layout");
            return false;
        }

        if (info.kind == CADF_SPACE_KIND_MODEL) {
            AcDbObjectPointer<AcDbBlockTableRecord> ms_btr(ms_btr_id, AcDb::kForWrite);
            if (ms_btr.openStatus() != Acad::eOk) {
                err = "failed to open ModelSpace for import";
                return false;
            }
            stamp_space_id(ms_btr.object(), info.space_id);
            if (!import_space_entities(
                    doc, info.space_id, ms_btr.object(), tables, ms_preserved, err)) {
                return false;
            }
            imported_model = true;
        } else if (info.kind == CADF_SPACE_KIND_PAPER && layout_mgr != nullptr) {
            const std::string_view name_sv = sv_from_cadf(info.name);
            if (name_sv.empty()) {
                continue;
            }
            incoming_paper_layouts.emplace_back(name_sv);
            const auto name_w = utf8_to_achar(name_sv);
            AcDbObjectId layout_id = layout_mgr->findLayoutNamed(name_w.c_str(), db);
            AcDbObjectId ps_btr_id;
            if (layout_id.isNull()) {
                if (layout_mgr->createLayout(name_w.c_str(), layout_id, ps_btr_id, db) !=
                    Acad::eOk) {
                    continue;
                }
            } else {
                AcDbObjectPointer<AcDbLayout> layout(layout_id, AcDb::kForRead);
                if (layout.openStatus() == Acad::eOk) {
                    ps_btr_id = layout->getBlockTableRecordId();
                }
            }
            if (ps_btr_id.isNull()) {
                continue;
            }
            AcDbObjectPointer<AcDbBlockTableRecord> ps_btr(ps_btr_id, AcDb::kForWrite);
            if (ps_btr.openStatus() != Acad::eOk) {
                continue;
            }
            const bool ps_preserved = clear_btr_entities(ps_btr.object(), true);
            stamp_space_id(ps_btr.object(), info.space_id);
            if (!import_space_entities(
                    doc, info.space_id, ps_btr.object(), tables, ps_preserved, err)) {
                return false;
            }
        }
    }

    // Delete stale PaperSpace layouts not present in the incoming CADF doc.
    // Incoming PaperSpace layouts were created above so AutoCAD always retains >= 1 PaperSpace
    // layout when the incoming doc has one.
    if (layout_mgr != nullptr) {
        auto is_incoming_paper = [&](std::string_view name) {
            for (const auto& inc : incoming_paper_layouts) {
                if (iequals_ascii(inc, name)) {
                    return true;
                }
            }
            return false;
        };

        std::vector<std::string> stale_layouts;
        AcDbObjectId layout_dict_id = db->layoutDictionaryId();
        if (!layout_dict_id.isNull()) {
            AcDbObjectPointer<AcDbDictionary> dict(layout_dict_id, AcDb::kForRead);
            if (dict.openStatus() == Acad::eOk) {
                AcDbDictionaryIterator* raw_it = dict->newIterator();
                if (raw_it != nullptr) {
                    for (; !raw_it->done(); raw_it->next()) {
                        AcDbObjectPointer<AcDbLayout> layout(raw_it->objectId(), AcDb::kForRead);
                        if (layout.openStatus() != Acad::eOk || layout->modelType()) {
                            continue;
                        }
                        const ACHAR* lname_w = nullptr;
                        if (layout->getLayoutName(lname_w) == Acad::eOk && lname_w != nullptr) {
                            const std::string lname = achar_to_utf8(lname_w);
                            if (!lname.empty() && !is_incoming_paper(lname)) {
                                stale_layouts.push_back(lname);
                            }
                        }
                    }
                    delete raw_it;
                }
            }
        }

        if (!stale_layouts.empty()) {
            layout_mgr->setCurrentLayout(ACRX_T("Model"), db);
            for (const std::string& lname : stale_layouts) {
                const auto name_w = utf8_to_achar(lname);
                layout_mgr->deleteLayout(name_w.c_str(), db);
            }
        }
    }

    // Fallback: if the document had no explicit Layout entry for ModelSpace, still import space 0.
    if (!imported_model) {
        AcDbObjectPointer<AcDbBlockTableRecord> ms_btr(ms_btr_id, AcDb::kForWrite);
        if (ms_btr.openStatus() == Acad::eOk) {
            stamp_space_id(ms_btr.object(), 0);
            if (!import_space_entities(doc, 0, ms_btr.object(), tables, ms_preserved, err)) {
                return false;
            }
        }
    }

    return true;
}

}  // namespace

bool cadf_import_into_db(AcDbDatabase* db, const char* path_utf8, std::string& err) {
    err.clear();
    if (db == nullptr) {
        err = "null AcDbDatabase";
        return false;
    }
    if (path_utf8 == nullptr || path_utf8[0] == '\0') {
        err = "empty input path";
        return false;
    }

    CadfDocGuard doc_guard;
    if (cadf_doc_open_path(path_utf8, nullptr, &doc_guard.doc) != CADF_OK) {
        err = last_ffi_err("cadf_doc_open_path");
        return false;
    }

    ScopedUndoDisable undo_guard(db);

    if (ensure_cadf_regapp(db) != Acad::eOk) {
        err = "failed to register RegApp CADF";
        return false;
    }

    // Clear existing CADF_SIDECAR before importing.
    clear_sidecar_xrecord(db);

    // Unlock and thaw all layers before clearing entities so locked/frozen layers never block
    // erasing stale entities or appending incoming ones.
    unlock_and_thaw_all_layers(db);
    clear_all_database_entities(db);
    erase_stale_blocks(db, doc_guard.doc);

    // Set $INSUNITS via explicit FFI lookup table.
    std::uint16_t cadf_units = 0;
    if (cadf_doc_get_units(doc_guard.doc, &cadf_units) == CADF_OK) {
        const std::uint16_t insunits = cadf_units_to_insunits(cadf_units);
        db->setInsunits(static_cast<AcDb::UnitsValue>(insunits));
    }

    ImportTables tables;
    // Phase 1: Core tables + empty AcDbBlockTableRecord shells (for v0.2 style BlockId refs).
    if (!upsert_linetypes(db, doc_guard.doc, tables, err)) {
        return false;
    }
    if (!upsert_text_styles(db, doc_guard.doc, tables, err)) {
        return false;
    }
    if (!upsert_layers(db, doc_guard.doc, tables, err)) {
        return false;
    }
    if (!create_block_shells(db, doc_guard.doc, tables, err)) {
        return false;
    }
    // Phase 2: v0.2 extended style tables (DimStyle, MLeaderStyle, TableStyle).
    if (!upsert_dim_styles(db, doc_guard.doc, tables, err)) {
        return false;
    }
    if (!upsert_mleader_styles(db, doc_guard.doc, tables, err)) {
        return false;
    }
    if (!upsert_table_styles(db, doc_guard.doc, tables, err)) {
        return false;
    }
    // Phase 3: Populate block definitions in leaf-first topological order.
    if (!import_blocks_topo(db, doc_guard.doc, tables, err)) {
        return false;
    }
    // Phase 4: Populate ModelSpace & PaperSpace layouts.
    if (!import_layouts(db, doc_guard.doc, tables, err)) {
        return false;
    }

    // Re-apply incoming CADF layer off/frozen/locked flags now that all entities are imported.
    finalize_layer_flags(db, doc_guard.doc, tables);

    // Export CSDC sidecar and persist to ACAD_NOD -> CADF_SIDECAR.
    CadfByteBufferGuard sidecar_buf;
    if (cadf_doc_export_sidecar_bytes(doc_guard.doc, &sidecar_buf.buf) != CADF_OK) {
        err = last_ffi_err("cadf_doc_export_sidecar_bytes");
        return false;
    }
    const std::uint8_t* sdata = cadf_byte_buffer_data(sidecar_buf.buf);
    const std::size_t slen = cadf_byte_buffer_len(sidecar_buf.buf);
    if (slen > 0 && sdata != nullptr) {
        if (write_sidecar_xrecord(db, sdata, slen, err) != Acad::eOk) {
            return false;
        }
    }

    return true;
}

}  // namespace cadf_arx
