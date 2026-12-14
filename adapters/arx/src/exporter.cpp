// SPDX-License-Identifier: MIT OR Apache-2.0
// AcDbDatabase -> CADF exporter for AutoCAD ObjectARX and BricsCAD BRX.

#include "exporter.hpp"

#include <algorithm>
#include <array>
#include <cmath>
#include <cstdint>
#include <string>
#include <string_view>
#include <unordered_map>
#include <unordered_set>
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

struct ObjectIdHash {
    std::size_t operator()(const AcDbObjectId& id) const noexcept {
        return std::hash<std::uintptr_t>{}(static_cast<std::uintptr_t>(id.asOldId()));
    }
};

CadfStrView cadf_sv(const std::string& s) {
    return CadfStrView{
        s.empty() ? nullptr : reinterpret_cast<const std::uint8_t*>(s.data()),
        s.size(),
    };
}

std::string last_ffi_err(const char* ctx) {
    const char* msg = cadf_last_error_message();
    if (msg != nullptr && msg[0] != '\0') {
        return std::string(ctx) + ": " + msg;
    }
    return std::string(ctx);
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

std::uint64_t handle_to_u64(const AcDbHandle& h) {
    return (static_cast<std::uint64_t>(h.high()) << 32) | static_cast<std::uint64_t>(h.low());
}

CadfColor from_accm_color(const AcCmColor& c) {
    CadfColor out{};
    if (c.isByLayer()) {
        out.tag = CADF_COLOR_BY_LAYER;
    } else if (c.isByBlock()) {
        out.tag = CADF_COLOR_BY_BLOCK;
    } else if (c.isByColor()) {
        out.tag = CADF_COLOR_TRUE_COLOR;
        out.r = c.red();
        out.g = c.green();
        out.b = c.blue();
    } else {
        out.tag = CADF_COLOR_INDEX;
        out.r = static_cast<std::uint8_t>(c.colorIndex() & 0xFF);
    }
    return out;
}

bool normalize_extrusion(const AcGeVector3d& normal, std::array<double, 3>& out_norm) {
    const double len = normal.length();
    if (len <= 1e-12) {
        out_norm = {0.0, 0.0, 1.0};
        return false;
    }
    const double nx = normal.x / len;
    const double ny = normal.y / len;
    const double nz = normal.z / len;
    if (std::fabs(nx) <= 1e-12 && std::fabs(ny) <= 1e-12 && std::fabs(nz - 1.0) <= 1e-12) {
        out_norm = {0.0, 0.0, 1.0};
        return false;
    }
    out_norm = {nx, ny, nz};
    return true;
}

struct TableStyleDefaults {
    std::uint32_t text_style_id = 0;
    double title_text_height = 0.25;
    double header_text_height = 0.18;
    double data_text_height = 0.18;
    CadfColor text_color{};
    CadfColor grid_color{};
    bool title_suppressed = false;
    bool header_suppressed = false;
};

struct ExportTables {
    std::unordered_map<AcDbObjectId, std::uint32_t, ObjectIdHash> linetypes;
    std::unordered_map<AcDbObjectId, std::uint32_t, ObjectIdHash> text_styles;
    std::unordered_map<AcDbObjectId, std::uint32_t, ObjectIdHash> layers;
    std::unordered_map<AcDbObjectId, std::uint32_t, ObjectIdHash> blocks;
    std::unordered_map<AcDbObjectId, std::uint32_t, ObjectIdHash> dim_styles;
    std::unordered_map<AcDbObjectId, std::uint32_t, ObjectIdHash> mleader_styles;
    std::unordered_map<AcDbObjectId, std::uint32_t, ObjectIdHash> table_styles;
    std::unordered_map<AcDbObjectId, TableStyleDefaults, ObjectIdHash> table_style_defaults;
    std::unordered_set<std::uint32_t> used_space_ids;
    std::unordered_set<std::uint64_t> used_entity_ids;
    std::uint32_t next_space_id = 1;
    std::uint64_t next_fallback_eid = 0x100000000ULL;
    AcDbObjectId bylayer_lt_id;
    AcDbObjectId byblock_lt_id;
    std::uint32_t default_lt_id = 0;
    std::uint32_t default_style_id = 0;
    std::uint32_t default_layer_id = 0;
    std::uint32_t default_dim_style_id = 0;
    std::uint32_t default_mleader_style_id = 0;
    std::uint32_t default_table_style_id = 0;

    std::uint32_t alloc_space_id(std::optional<std::uint32_t> preferred) {
        if (preferred.has_value() && used_space_ids.insert(*preferred).second) {
            if (*preferred >= next_space_id) {
                next_space_id = *preferred + 1;
            }
            return *preferred;
        }
        while (!used_space_ids.insert(next_space_id).second) {
            ++next_space_id;
        }
        return next_space_id++;
    }

    std::uint64_t alloc_entity_id(const AcDbEntity* ent) {
        if (auto eid = read_entity_id(ent); eid.has_value() && *eid != 0) {
            if (used_entity_ids.insert(*eid).second) {
                return *eid;
            }
        }
        AcDbHandle h;
        ent->getAcDbHandle(h);
        const std::uint64_t hval = handle_to_u64(h);
        if (hval != 0 && used_entity_ids.insert(hval).second) {
            return hval;
        }
        while (!used_entity_ids.insert(next_fallback_eid).second) {
            ++next_fallback_eid;
        }
        return next_fallback_eid++;
    }
};

struct SpaceExportJob {
    std::uint32_t space_id = 0;
    AcDbObjectId btr_id;
    bool skip_viewports = false;
};

bool export_linetypes(AcDbDatabase* db, CadfDoc* doc, ExportTables& tables, std::string& err) {
    AcDbLinetypeTable* raw_tbl = nullptr;
    if (db->getLinetypeTable(raw_tbl, AcDb::kForRead) != Acad::eOk || raw_tbl == nullptr) {
        err = "failed to open AcDbLinetypeTable";
        return false;
    }
    AcDbObjectPointer<AcDbLinetypeTable> tbl;
    tbl.acquire(raw_tbl);

    AcDbLinetypeTableIterator* raw_it = nullptr;
    if (tbl->newIterator(raw_it) != Acad::eOk || raw_it == nullptr) {
        err = "failed to iterate AcDbLinetypeTable";
        return false;
    }

    std::uint32_t next_id = 1;
    bool have_default = false;
    for (; !raw_it->done(); raw_it->step()) {
        AcDbLinetypeTableRecord* raw_rec = nullptr;
        if (raw_it->getRecord(raw_rec, AcDb::kForRead) != Acad::eOk || raw_rec == nullptr) {
            continue;
        }
        AcDbObjectPointer<AcDbLinetypeTableRecord> rec;
        rec.acquire(raw_rec);

        const ACHAR* name_w = nullptr;
        if (rec->getName(name_w) != Acad::eOk || name_w == nullptr) {
            continue;
        }
        const std::string name = achar_to_utf8(name_w);
        if (iequals_ascii(name, "ByLayer")) {
            tables.bylayer_lt_id = rec->objectId();
            continue;
        }
        if (iequals_ascii(name, "ByBlock")) {
            tables.byblock_lt_id = rec->objectId();
            continue;
        }

        const ACHAR* desc_w = nullptr;
        std::string desc;
        if (rec->comments(desc_w) == Acad::eOk && desc_w != nullptr) {
            desc = achar_to_utf8(desc_w);
        }

        const int num_dashes = rec->numDashes();
        std::vector<double> dashes;
        if (num_dashes > 0) {
            dashes.reserve(static_cast<std::size_t>(num_dashes));
            for (int d = 0; d < num_dashes; ++d) {
                dashes.push_back(rec->dashLengthAt(d));
            }
        }

        const std::uint32_t id = iequals_ascii(name, "Continuous") ? 0u : next_id++;
        CadfLinetypeInfo info{};
        info.id = id;
        info.name = cadf_sv(name);
        info.description = cadf_sv(desc);
        info.dashes_ptr = dashes.empty() ? nullptr : dashes.data();
        info.dashes_len = dashes.size();

        if (cadf_doc_upsert_linetype(doc, &info) != CADF_OK) {
            delete raw_it;
            err = last_ffi_err("cadf_doc_upsert_linetype");
            return false;
        }
        tables.linetypes[rec->objectId()] = id;
        if (!have_default || id == 0) {
            tables.default_lt_id = id;
            have_default = true;
        }
    }
    delete raw_it;
    return true;
}

bool export_text_styles(AcDbDatabase* db, CadfDoc* doc, ExportTables& tables, std::string& err) {
    AcDbTextStyleTable* raw_tbl = nullptr;
    if (db->getTextStyleTable(raw_tbl, AcDb::kForRead) != Acad::eOk || raw_tbl == nullptr) {
        err = "failed to open AcDbTextStyleTable";
        return false;
    }
    AcDbObjectPointer<AcDbTextStyleTable> tbl;
    tbl.acquire(raw_tbl);

    AcDbTextStyleTableIterator* raw_it = nullptr;
    if (tbl->newIterator(raw_it) != Acad::eOk || raw_it == nullptr) {
        err = "failed to iterate AcDbTextStyleTable";
        return false;
    }

    std::uint32_t next_id = 1;
    bool have_default = false;
    for (; !raw_it->done(); raw_it->step()) {
        AcDbTextStyleTableRecord* raw_rec = nullptr;
        if (raw_it->getRecord(raw_rec, AcDb::kForRead) != Acad::eOk || raw_rec == nullptr) {
            continue;
        }
        AcDbObjectPointer<AcDbTextStyleTableRecord> rec;
        rec.acquire(raw_rec);

        const ACHAR* name_w = nullptr;
        if (rec->getName(name_w) != Acad::eOk || name_w == nullptr) {
            continue;
        }
        const std::string name = achar_to_utf8(name_w);
        if (name.empty()) {
            continue;
        }

        const ACHAR* font_w = nullptr;
        std::string font;
        if (rec->fileName(font_w) == Acad::eOk && font_w != nullptr) {
            font = achar_to_utf8(font_w);
        }

        const std::uint32_t id = iequals_ascii(name, "Standard") ? 0u : next_id++;
        const double fixed_h = rec->textSize();
        const double xscale = rec->xScale();

        CadfTextStyleInfo info{};
        info.id = id;
        info.name = cadf_sv(name);
        info.font = cadf_sv(font);
        info.fixed_height = fixed_h >= 0.0 ? fixed_h : 0.0;
        info.width_factor = xscale > 0.0 ? xscale : 1.0;
        info.oblique_angle = rec->obliquingAngle();

        if (cadf_doc_upsert_text_style(doc, &info) != CADF_OK) {
            delete raw_it;
            err = last_ffi_err("cadf_doc_upsert_text_style");
            return false;
        }
        tables.text_styles[rec->objectId()] = id;
        if (!have_default || id == 0) {
            tables.default_style_id = id;
            have_default = true;
        }
    }
    delete raw_it;
    return true;
}

bool export_layers(AcDbDatabase* db, CadfDoc* doc, ExportTables& tables, std::string& err) {
    AcDbLayerTable* raw_tbl = nullptr;
    if (db->getLayerTable(raw_tbl, AcDb::kForRead) != Acad::eOk || raw_tbl == nullptr) {
        err = "failed to open AcDbLayerTable";
        return false;
    }
    AcDbObjectPointer<AcDbLayerTable> tbl;
    tbl.acquire(raw_tbl);

    AcDbLayerTableIterator* raw_it = nullptr;
    if (tbl->newIterator(raw_it) != Acad::eOk || raw_it == nullptr) {
        err = "failed to iterate AcDbLayerTable";
        return false;
    }

    struct RawLayer {
        AcDbObjectId oid;
        std::string name;
        CadfColor color;
        std::uint32_t linetype_id;
        std::int16_t lineweight;
        std::uint16_t flags;
        std::optional<std::uint32_t> preferred_id;
    };
    std::vector<RawLayer> raw_layers;

    for (; !raw_it->done(); raw_it->step()) {
        AcDbLayerTableRecord* raw_rec = nullptr;
        if (raw_it->getRecord(raw_rec, AcDb::kForRead) != Acad::eOk || raw_rec == nullptr) {
            continue;
        }
        AcDbObjectPointer<AcDbLayerTableRecord> rec;
        rec.acquire(raw_rec);

        const ACHAR* name_w = nullptr;
        if (rec->getName(name_w) != Acad::eOk || name_w == nullptr) {
            continue;
        }
        RawLayer rl;
        rl.oid = rec->objectId();
        rl.name = achar_to_utf8(name_w);
        rl.color = from_accm_color(rec->color());

        auto lt_it = tables.linetypes.find(rec->linetypeObjectId());
        rl.linetype_id =
            (lt_it != tables.linetypes.end()) ? lt_it->second : tables.default_lt_id;
        rl.lineweight = static_cast<std::int16_t>(rec->lineWeight());
        rl.flags = 0;
        if (rec->isOff()) rl.flags |= CADF_LAYER_FLAG_OFF;
        if (rec->isFrozen()) rl.flags |= CADF_LAYER_FLAG_FROZEN;
        if (rec->isLocked()) rl.flags |= CADF_LAYER_FLAG_LOCKED;
        if (rec->isPlottable()) rl.flags |= CADF_LAYER_FLAG_PLOTTABLE;
        rl.preferred_id = read_layer_id(rec.object());
        if (!rl.preferred_id.has_value() && rl.name == "0") {
            rl.preferred_id = 0u;
        }
        raw_layers.push_back(std::move(rl));
    }
    delete raw_it;

    std::unordered_set<std::uint32_t> used_layer_ids;
    std::uint32_t next_id = 1;
    // First pass: claim preferred IDs.
    for (const auto& rl : raw_layers) {
        if (rl.preferred_id.has_value()) {
            used_layer_ids.insert(*rl.preferred_id);
        }
    }

    std::unordered_set<std::uint32_t> assigned_ids;
    bool have_default = false;
    for (const auto& rl : raw_layers) {
        std::uint32_t id = 0;
        if (rl.preferred_id.has_value() && assigned_ids.insert(*rl.preferred_id).second) {
            id = *rl.preferred_id;
        } else {
            while (used_layer_ids.count(next_id) > 0 || !assigned_ids.insert(next_id).second) {
                ++next_id;
            }
            id = next_id++;
        }

        CadfLayerInfo info{};
        info.id = id;
        info.name = cadf_sv(rl.name);
        info.color = rl.color;
        info.linetype_id = rl.linetype_id;
        info.lineweight = rl.lineweight;
        info.flags = rl.flags;

        if (cadf_doc_upsert_layer(doc, &info) != CADF_OK) {
            err = last_ffi_err("cadf_doc_upsert_layer");
            return false;
        }
        tables.layers[rl.oid] = id;
        if (!have_default || rl.name == "0") {
            tables.default_layer_id = id;
            have_default = true;
        }
    }
    return true;
}

bool export_layouts_and_blocks(AcDbDatabase* db,
                               CadfDoc* doc,
                               ExportTables& tables,
                               std::vector<SpaceExportJob>& jobs,
                               std::string& err) {
    // 1. Export layouts from layout dictionary.
    AcDbObjectId layout_dict_id = db->layoutDictionaryId();
    if (!layout_dict_id.isNull()) {
        AcDbObjectPointer<AcDbDictionary> dict(layout_dict_id, AcDb::kForRead);
        if (dict.openStatus() == Acad::eOk) {
            AcDbDictionaryIterator* raw_it = dict->newIterator();
            if (raw_it != nullptr) {
                for (; !raw_it->done(); raw_it->next()) {
                    AcDbObjectId lid = raw_it->objectId();
                    AcDbObjectPointer<AcDbLayout> layout(lid, AcDb::kForRead);
                    if (layout.openStatus() != Acad::eOk) {
                        continue;
                    }
                    const ACHAR* lname_w = nullptr;
                    if (layout->getLayoutName(lname_w) != Acad::eOk || lname_w == nullptr) {
                        continue;
                    }
                    const std::string lname = achar_to_utf8(lname_w);
                    const AcDbObjectId btr_id = layout->getBlockTableRecordId();
                    if (btr_id.isNull()) {
                        continue;
                    }
                    const bool is_model = layout->modelType();

                    std::optional<std::uint32_t> pref_sid;
                    {
                        AcDbObjectPointer<AcDbBlockTableRecord> btr(btr_id, AcDb::kForRead);
                        if (btr.openStatus() == Acad::eOk) {
                            pref_sid = read_space_id(btr.object());
                        }
                    }
                    if (!pref_sid.has_value() && is_model) {
                        pref_sid = 0u;
                    }
                    const std::uint32_t sid = tables.alloc_space_id(pref_sid);

                    CadfLayoutInfo info{};
                    info.space_id = sid;
                    info.name = cadf_sv(lname);
                    info.kind = is_model ? CADF_SPACE_KIND_MODEL : CADF_SPACE_KIND_PAPER;
                    info.extents = CadfAabb3{{0.0, 0.0, 0.0}, {0.0, 0.0, 0.0}};
                    info.active = is_model;

                    if (cadf_doc_upsert_layout(doc, &info) != CADF_OK) {
                        delete raw_it;
                        err = last_ffi_err("cadf_doc_upsert_layout");
                        return false;
                    }
                    jobs.push_back(SpaceExportJob{sid, btr_id, !is_model});
                }
                delete raw_it;
            }
        }
    }

    // 2. Export user block definitions from AcDbBlockTable.
    AcDbBlockTable* raw_bt = nullptr;
    if (db->getBlockTable(raw_bt, AcDb::kForRead) != Acad::eOk || raw_bt == nullptr) {
        err = "failed to open AcDbBlockTable";
        return false;
    }
    AcDbObjectPointer<AcDbBlockTable> bt;
    bt.acquire(raw_bt);

    AcDbBlockTableIterator* raw_it = nullptr;
    if (bt->newIterator(raw_it) != Acad::eOk || raw_it == nullptr) {
        err = "failed to iterate AcDbBlockTable";
        return false;
    }

    std::uint32_t next_block_id = 1;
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
        const ACHAR* bname_w = nullptr;
        if (btr->getName(bname_w) != Acad::eOk || bname_w == nullptr) {
            continue;
        }
        const std::string bname = achar_to_utf8(bname_w);
        if (bname.empty() || bname[0] == '*') {
            continue;
        }

        const std::uint32_t bid = next_block_id++;
        const std::uint32_t sid = tables.alloc_space_id(read_space_id(btr.object()));
        const AcGePoint3d orig = btr->origin();

        CadfBlockDefInfo info{};
        info.id = bid;
        info.name = cadf_sv(bname);
        info.base_point[0] = orig.x;
        info.base_point[1] = orig.y;
        info.base_point[2] = orig.z;
        info.local_aabb = CadfAabb3{{0.0, 0.0, 0.0}, {0.0, 0.0, 0.0}};
        info.space_id = sid;

        if (cadf_doc_upsert_block_def(doc, &info) != CADF_OK) {
            delete raw_it;
            err = last_ffi_err("cadf_doc_upsert_block_def");
            return false;
        }
        tables.blocks[btr->objectId()] = bid;
        jobs.push_back(SpaceExportJob{sid, btr->objectId(), false});
    }
    delete raw_it;
    return true;
}

double finite_pos(double v, double fallback) {
    return std::isfinite(v) && v > 0.0 ? v : fallback;
}

double finite_nonneg(double v, double fallback = 0.0) {
    return std::isfinite(v) && v >= 0.0 ? v : fallback;
}

double finite_or(double v, double fallback = 0.0) {
    return std::isfinite(v) ? v : fallback;
}

bool cadf_colors_equal(const CadfColor& a, const CadfColor& b) {
    return a.tag == b.tag && a.r == b.r && a.g == b.g && a.b == b.b;
}

bool export_dim_styles(AcDbDatabase* db, CadfDoc* doc, ExportTables& tables, std::string& err) {
    AcDbDimStyleTable* raw_tbl = nullptr;
    if (db->getDimStyleTable(raw_tbl, AcDb::kForRead) != Acad::eOk || raw_tbl == nullptr) {
        return true;
    }
    AcDbObjectPointer<AcDbDimStyleTable> tbl;
    tbl.acquire(raw_tbl);

    AcDbDimStyleTableIterator* raw_it = nullptr;
    if (tbl->newIterator(raw_it) != Acad::eOk || raw_it == nullptr) {
        return true;
    }

    std::uint32_t next_id = 1;
    bool used_zero = false;
    bool have_default = false;
    for (; !raw_it->done(); raw_it->step()) {
        AcDbDimStyleTableRecord* raw_rec = nullptr;
        if (raw_it->getRecord(raw_rec, AcDb::kForRead) != Acad::eOk || raw_rec == nullptr) {
            continue;
        }
        AcDbObjectPointer<AcDbDimStyleTableRecord> rec;
        rec.acquire(raw_rec);

        const ACHAR* name_w = nullptr;
        if (rec->getName(name_w) != Acad::eOk || name_w == nullptr) {
            continue;
        }
        const std::string name = achar_to_utf8(name_w);
        if (name.empty()) {
            continue;
        }

        std::uint32_t id = 0;
        if (!used_zero && iequals_ascii(name, "Standard")) {
            id = 0;
            used_zero = true;
        } else {
            id = next_id++;
        }

        CadfDimStyleInfo info{};
        info.struct_size = sizeof(CadfDimStyleInfo);
        info.id = id;
        info.name = cadf_sv(name);

        auto ts_it = tables.text_styles.find(rec->dimtxsty());
        info.text_style_id =
            (ts_it != tables.text_styles.end()) ? ts_it->second : tables.default_style_id;

        if (auto it = tables.linetypes.find(rec->dimltype()); it != tables.linetypes.end()) {
            info.has_dim_linetype_id = true;
            info.dim_linetype_id = it->second;
        }
        if (auto it = tables.linetypes.find(rec->dimltex1()); it != tables.linetypes.end()) {
            info.has_ext1_linetype_id = true;
            info.ext1_linetype_id = it->second;
        }
        if (auto it = tables.linetypes.find(rec->dimltex2()); it != tables.linetypes.end()) {
            info.has_ext2_linetype_id = true;
            info.ext2_linetype_id = it->second;
        }
        if (auto it = tables.blocks.find(rec->dimblk1()); it != tables.blocks.end()) {
            info.has_arrow_block_1 = true;
            info.arrow_block_1 = it->second;
        }
        if (auto it = tables.blocks.find(rec->dimblk2()); it != tables.blocks.end()) {
            info.has_arrow_block_2 = true;
            info.arrow_block_2 = it->second;
        }
        if (auto it = tables.blocks.find(rec->dimldrblk()); it != tables.blocks.end()) {
            info.has_leader_arrow_block = true;
            info.leader_arrow_block = it->second;
        }

        info.text_height = finite_pos(rec->dimtxt(), 2.5);
        info.arrow_size = finite_nonneg(rec->dimasz(), 2.5);
        info.ext_line_offset = finite_nonneg(rec->dimexo(), 0.625);
        info.ext_line_extend = finite_nonneg(rec->dimexe(), 1.25);
        info.text_gap = finite_or(rec->dimgap(), 0.625);
        info.scale_factor = finite_nonneg(rec->dimscale(), 1.0);
        const double lfac = rec->dimlfac();
        info.linear_scale = (std::isfinite(lfac) && std::fabs(lfac) > 1e-12) ? lfac : 1.0;
        info.tick_size = finite_nonneg(rec->dimtsz(), 0.0);
        info.center_mark_size = finite_or(rec->dimcen(), 2.5);
        info.dim_line_increment = finite_nonneg(rec->dimdli(), 3.75);
        info.rounding = finite_nonneg(rec->dimrnd(), 0.0);

        info.dim_line_color = from_accm_color(rec->dimclrd());
        info.ext_line_color = from_accm_color(rec->dimclre());
        info.text_color = from_accm_color(rec->dimclrt());
        info.dim_line_weight = static_cast<std::int16_t>(rec->dimlwd());
        info.ext_line_weight = static_cast<std::int16_t>(rec->dimlwe());

        info.linear_precision = static_cast<std::uint8_t>(std::clamp(rec->dimdec(), 0, 12));
        info.angular_precision = static_cast<std::uint8_t>(std::clamp(rec->dimadec(), 0, 12));
        info.linear_unit_format = static_cast<std::uint8_t>(std::clamp(rec->dimlunit(), 0, 255));
        info.angular_unit_format = static_cast<std::uint8_t>(std::clamp(rec->dimaunit(), 0, 255));
        info.zero_suppression = static_cast<std::uint8_t>(std::clamp(rec->dimzin(), 0, 255));
        info.angular_zero_suppression =
            static_cast<std::uint8_t>(std::clamp(rec->dimazin(), 0, 255));
        const ACHAR sep = rec->dimdsep();
        info.decimal_separator =
            (sep > 0 && sep < 128) ? static_cast<std::uint8_t>(sep) : static_cast<std::uint8_t>('.');
        info.text_vertical_pos = static_cast<std::uint8_t>(std::clamp(rec->dimtad(), 0, 255));
        info.text_horizontal_pos = static_cast<std::uint8_t>(std::clamp(rec->dimjust(), 0, 255));
        info.text_alignment_flags = static_cast<std::uint8_t>(
            (rec->dimtih() ? 1u : 0u) | (rec->dimtoh() ? 2u : 0u));
        info.suppress_flags = static_cast<std::uint8_t>(
            (rec->dimsd1() ? 1u : 0u) | (rec->dimsd2() ? 2u : 0u) |
            (rec->dimse1() ? 4u : 0u) | (rec->dimse2() ? 8u : 0u));

        const std::string post_fix =
            rec->dimpost() != nullptr ? achar_to_utf8(rec->dimpost()) : std::string{};
        const std::string alt_post_fix =
            rec->dimapost() != nullptr ? achar_to_utf8(rec->dimapost()) : std::string{};
        info.post_fix = cadf_sv(post_fix);
        info.alt_units_enabled = rec->dimalt();
        info.alt_scale = finite_pos(rec->dimaltf(), 25.4);
        info.alt_precision = static_cast<std::uint8_t>(std::clamp(rec->dimaltd(), 0, 12));
        info.alt_post_fix = cadf_sv(alt_post_fix);

        if (cadf_doc_upsert_dim_style(doc, &info) != CADF_OK) {
            delete raw_it;
            err = last_ffi_err("cadf_doc_upsert_dim_style");
            return false;
        }
        tables.dim_styles[rec->objectId()] = id;
        if (!have_default || id == 0) {
            tables.default_dim_style_id = id;
            have_default = true;
        }
    }
    delete raw_it;
    return true;
}

bool export_mleader_styles(AcDbDatabase* db, CadfDoc* doc, ExportTables& tables, std::string& err) {
    AcDbDictionary* raw_nod = nullptr;
    if (db->getNamedObjectsDictionary(raw_nod, AcDb::kForRead) != Acad::eOk || raw_nod == nullptr) {
        return true;
    }
    AcDbObjectPointer<AcDbDictionary> nod;
    nod.acquire(raw_nod);

    AcDbObjectId dict_id;
    if (nod->getAt(ACRX_T("ACAD_MLEADERSTYLE"), dict_id) != Acad::eOk || dict_id.isNull()) {
        return true;
    }
    AcDbObjectPointer<AcDbDictionary> dict(dict_id, AcDb::kForRead);
    if (dict.openStatus() != Acad::eOk) {
        return true;
    }

    AcDbDictionaryIterator* raw_it = dict->newIterator();
    if (raw_it == nullptr) {
        return true;
    }

    std::uint32_t next_id = 1;
    bool used_zero = false;
    bool have_default = false;
    for (; !raw_it->done(); raw_it->next()) {
        AcDbObjectPointer<AcDbMLeaderStyle> rec(raw_it->objectId(), AcDb::kForRead);
        if (rec.openStatus() != Acad::eOk) {
            continue;
        }
        std::string name = raw_it->name() != nullptr ? achar_to_utf8(raw_it->name()) : std::string{};
        if (name.empty()) {
            ACHAR* raw_name = nullptr;
            if (rec->getName(raw_name) == Acad::eOk) {
                name = take_achar_utf8(raw_name);
            }
        }
        if (name.empty()) {
            continue;
        }

        std::uint32_t id = 0;
        if (!used_zero && iequals_ascii(name, "Standard")) {
            id = 0;
            used_zero = true;
        } else {
            id = next_id++;
        }

        CadfMLeaderStyleInfo info{};
        info.struct_size = sizeof(CadfMLeaderStyleInfo);
        info.id = id;
        info.name = cadf_sv(name);

        auto ts_it = tables.text_styles.find(rec->textStyleId());
        info.text_style_id =
            (ts_it != tables.text_styles.end()) ? ts_it->second : tables.default_style_id;

        if (auto it = tables.blocks.find(rec->arrowSymbolId()); it != tables.blocks.end()) {
            info.has_arrow_block_id = true;
            info.arrow_block_id = it->second;
        }
        if (auto it = tables.blocks.find(rec->blockId()); it != tables.blocks.end()) {
            info.has_content_block_id = true;
            info.content_block_id = it->second;
        }
        if (auto it = tables.linetypes.find(rec->leaderLineTypeId()); it != tables.linetypes.end()) {
            info.has_leader_linetype_id = true;
            info.leader_linetype_id = it->second;
        }

        info.leader_color = from_accm_color(rec->leaderLineColor());
        info.text_color = from_accm_color(rec->textColor());
        info.leader_lineweight = static_cast<std::int16_t>(mleader_style_lineweight(rec.object()));

        switch (rec->leaderLineType()) {
            case AcDbMLeaderStyle::kInVisibleLeader:
                info.leader_type = 0;
                break;
            case AcDbMLeaderStyle::kSplineLeader:
                info.leader_type = 2;
                break;
            case AcDbMLeaderStyle::kStraightLeader:
            default:
                info.leader_type = 1;
                break;
        }
        switch (rec->contentType()) {
            case AcDbMLeaderStyle::kNoneContent:
                info.content_type = 0;
                break;
            case AcDbMLeaderStyle::kBlockContent:
                info.content_type = 1;
                break;
            case AcDbMLeaderStyle::kMTextContent:
            default:
                info.content_type = 2;
                break;
        }

        info.arrow_size = finite_nonneg(rec->arrowSize(), 0.18);
        info.text_height = finite_pos(rec->textHeight(), 0.18);
        info.dogleg_length = finite_nonneg(rec->doglegLength(), 0.36);
        info.landing_gap = finite_nonneg(rec->landingGap(), 0.09);
        info.enable_landing = rec->enableLanding();
        info.enable_dogleg = rec->enableDogleg();
        info.scale = finite_pos(rec->scale(), 1.0);

        if (cadf_doc_upsert_mleader_style(doc, &info) != CADF_OK) {
            delete raw_it;
            err = last_ffi_err("cadf_doc_upsert_mleader_style");
            return false;
        }
        tables.mleader_styles[rec->objectId()] = id;
        if (!have_default || id == 0) {
            tables.default_mleader_style_id = id;
            have_default = true;
        }
    }
    delete raw_it;
    return true;
}

bool export_table_styles(AcDbDatabase* db, CadfDoc* doc, ExportTables& tables, std::string& err) {
    AcDbObjectId dict_id = db->tableStyleDictionaryId();
    if (dict_id.isNull()) {
        return true;
    }
    AcDbObjectPointer<AcDbDictionary> dict(dict_id, AcDb::kForRead);
    if (dict.openStatus() != Acad::eOk) {
        return true;
    }

    AcDbDictionaryIterator* raw_it = dict->newIterator();
    if (raw_it == nullptr) {
        return true;
    }

    std::uint32_t next_id = 1;
    bool used_zero = false;
    bool have_default = false;
    for (; !raw_it->done(); raw_it->next()) {
        AcDbObjectPointer<AcDbTableStyle> rec(raw_it->objectId(), AcDb::kForRead);
        if (rec.openStatus() != Acad::eOk) {
            continue;
        }
        const std::string name =
            raw_it->name() != nullptr ? achar_to_utf8(raw_it->name()) : std::string{};
        if (name.empty()) {
            continue;
        }

        std::uint32_t id = 0;
        if (!used_zero && iequals_ascii(name, "Standard")) {
            id = 0;
            used_zero = true;
        } else {
            id = next_id++;
        }

        CadfTableStyleInfo info{};
        info.struct_size = sizeof(CadfTableStyleInfo);
        info.id = id;
        info.name = cadf_sv(name);

        auto ts_it = tables.text_styles.find(rec->textStyle(AcDb::kDataRow));
        info.text_style_id =
            (ts_it != tables.text_styles.end()) ? ts_it->second : tables.default_style_id;

        info.flow_direction = (rec->flowDirection() == AcDb::kBtoT) ? 1 : 0;
        info.horizontal_cell_margin = finite_nonneg(rec->horzCellMargin(), 0.06);
        info.vertical_cell_margin = finite_nonneg(rec->vertCellMargin(), 0.06);
        info.title_suppressed = rec->isTitleSuppressed();
        info.header_suppressed = rec->isHeaderSuppressed();
        info.title_text_height = finite_pos(rec->textHeight(AcDb::kTitleRow), 0.25);
        info.header_text_height = finite_pos(rec->textHeight(AcDb::kHeaderRow), 0.18);
        info.data_text_height = finite_pos(rec->textHeight(AcDb::kDataRow), 0.18);
        info.grid_color = from_accm_color(table_style_grid_color(rec.object()));
        info.text_color = from_accm_color(rec->color(AcDb::kDataRow));
        info.has_fill_color = !rec->isBackgroundColorNone(AcDb::kDataRow);
        if (info.has_fill_color) {
            info.fill_color = from_accm_color(rec->backgroundColor(AcDb::kDataRow));
        }

        if (cadf_doc_upsert_table_style(doc, &info) != CADF_OK) {
            delete raw_it;
            err = last_ffi_err("cadf_doc_upsert_table_style");
            return false;
        }
        tables.table_styles[rec->objectId()] = id;
        tables.table_style_defaults[rec->objectId()] = TableStyleDefaults{
            info.text_style_id,
            info.title_text_height,
            info.header_text_height,
            info.data_text_height,
            info.text_color,
            info.grid_color,
            info.title_suppressed,
            info.header_suppressed,
        };
        if (!have_default || id == 0) {
            tables.default_table_style_id = id;
            have_default = true;
        }
    }
    delete raw_it;
    return true;
}

CadfDimStyleOverrides extract_dim_style_overrides(const AcDbDimStyleTableRecord* ovr,
                                                  const AcDbObjectId& base_style_oid,
                                                  const ExportTables& tables,
                                                  std::string& out_post_fix_storage) {
    CadfDimStyleOverrides out{};
    out_post_fix_storage.clear();
    if (ovr == nullptr || base_style_oid.isNull()) {
        return out;
    }
    AcDbObjectPointer<AcDbDimStyleTableRecord> base(base_style_oid, AcDb::kForRead);
    if (base.openStatus() != Acad::eOk) {
        return out;
    }

    auto diff_f64 = [](double a, double b) {
        return std::isfinite(a) && std::isfinite(b) && std::fabs(a - b) > 1e-9;
    };

    if (ovr->dimtxsty() != base->dimtxsty()) {
        if (auto it = tables.text_styles.find(ovr->dimtxsty()); it != tables.text_styles.end()) {
            out.mask |= CADF_DIM_OVR_TEXT_STYLE_ID;
            out.text_style_id = it->second;
        }
    }
    if (diff_f64(ovr->dimtxt(), base->dimtxt()) && ovr->dimtxt() > 0.0) {
        out.mask |= CADF_DIM_OVR_TEXT_HEIGHT;
        out.text_height = ovr->dimtxt();
    }
    if (diff_f64(ovr->dimasz(), base->dimasz()) && ovr->dimasz() >= 0.0) {
        out.mask |= CADF_DIM_OVR_ARROW_SIZE;
        out.arrow_size = ovr->dimasz();
    }
    if (diff_f64(ovr->dimexo(), base->dimexo()) && ovr->dimexo() >= 0.0) {
        out.mask |= CADF_DIM_OVR_EXT_LINE_OFFSET;
        out.ext_line_offset = ovr->dimexo();
    }
    if (diff_f64(ovr->dimexe(), base->dimexe()) && ovr->dimexe() >= 0.0) {
        out.mask |= CADF_DIM_OVR_EXT_LINE_EXTEND;
        out.ext_line_extend = ovr->dimexe();
    }
    if (diff_f64(ovr->dimgap(), base->dimgap())) {
        out.mask |= CADF_DIM_OVR_TEXT_GAP;
        out.text_gap = ovr->dimgap();
    }
    if (diff_f64(ovr->dimscale(), base->dimscale()) && ovr->dimscale() >= 0.0) {
        out.mask |= CADF_DIM_OVR_SCALE_FACTOR;
        out.scale_factor = ovr->dimscale();
    }
    if (diff_f64(ovr->dimlfac(), base->dimlfac()) && std::fabs(ovr->dimlfac()) > 1e-12) {
        out.mask |= CADF_DIM_OVR_LINEAR_SCALE;
        out.linear_scale = ovr->dimlfac();
    }
    if (diff_f64(ovr->dimtsz(), base->dimtsz()) && ovr->dimtsz() >= 0.0) {
        out.mask |= CADF_DIM_OVR_TICK_SIZE;
        out.tick_size = ovr->dimtsz();
    }
    if (diff_f64(ovr->dimcen(), base->dimcen())) {
        out.mask |= CADF_DIM_OVR_CENTER_MARK_SIZE;
        out.center_mark_size = ovr->dimcen();
    }

    const CadfColor c_clrd = from_accm_color(ovr->dimclrd());
    if (!cadf_colors_equal(c_clrd, from_accm_color(base->dimclrd()))) {
        out.mask |= CADF_DIM_OVR_DIM_LINE_COLOR;
        out.dim_line_color = c_clrd;
    }
    const CadfColor c_clre = from_accm_color(ovr->dimclre());
    if (!cadf_colors_equal(c_clre, from_accm_color(base->dimclre()))) {
        out.mask |= CADF_DIM_OVR_EXT_LINE_COLOR;
        out.ext_line_color = c_clre;
    }
    const CadfColor c_clrt = from_accm_color(ovr->dimclrt());
    if (!cadf_colors_equal(c_clrt, from_accm_color(base->dimclrt()))) {
        out.mask |= CADF_DIM_OVR_TEXT_COLOR;
        out.text_color = c_clrt;
    }
    if (ovr->dimlwd() != base->dimlwd()) {
        out.mask |= CADF_DIM_OVR_DIM_LINE_WEIGHT;
        out.dim_line_weight = static_cast<std::int16_t>(ovr->dimlwd());
    }
    if (ovr->dimlwe() != base->dimlwe()) {
        out.mask |= CADF_DIM_OVR_EXT_LINE_WEIGHT;
        out.ext_line_weight = static_cast<std::int16_t>(ovr->dimlwe());
    }
    if (ovr->dimdec() != base->dimdec()) {
        out.mask |= CADF_DIM_OVR_LINEAR_PRECISION;
        out.linear_precision = static_cast<std::uint8_t>(std::clamp(ovr->dimdec(), 0, 12));
    }
    if (ovr->dimadec() != base->dimadec()) {
        out.mask |= CADF_DIM_OVR_ANGULAR_PRECISION;
        out.angular_precision = static_cast<std::uint8_t>(std::clamp(ovr->dimadec(), 0, 12));
    }
    if (ovr->dimlunit() != base->dimlunit()) {
        out.mask |= CADF_DIM_OVR_LINEAR_UNIT_FORMAT;
        out.linear_unit_format = static_cast<std::uint8_t>(std::clamp(ovr->dimlunit(), 0, 255));
    }
    if (ovr->dimaunit() != base->dimaunit()) {
        out.mask |= CADF_DIM_OVR_ANGULAR_UNIT_FORMAT;
        out.angular_unit_format = static_cast<std::uint8_t>(std::clamp(ovr->dimaunit(), 0, 255));
    }
    if (ovr->dimzin() != base->dimzin()) {
        out.mask |= CADF_DIM_OVR_ZERO_SUPPRESSION;
        out.zero_suppression = static_cast<std::uint8_t>(std::clamp(ovr->dimzin(), 0, 255));
    }
    if (ovr->dimazin() != base->dimazin()) {
        out.mask |= CADF_DIM_OVR_ANGULAR_ZERO_SUPPRESSION;
        out.angular_zero_suppression = static_cast<std::uint8_t>(std::clamp(ovr->dimazin(), 0, 255));
    }
    if (ovr->dimdsep() != base->dimdsep()) {
        const ACHAR sep = ovr->dimdsep();
        if (sep > 0 && sep < 128) {
            out.mask |= CADF_DIM_OVR_DECIMAL_SEPARATOR;
            out.decimal_separator = static_cast<std::uint8_t>(sep);
        }
    }
    if (ovr->dimtad() != base->dimtad()) {
        out.mask |= CADF_DIM_OVR_TEXT_VERTICAL_POS;
        out.text_vertical_pos = static_cast<std::uint8_t>(std::clamp(ovr->dimtad(), 0, 255));
    }
    if (ovr->dimjust() != base->dimjust()) {
        out.mask |= CADF_DIM_OVR_TEXT_HORIZONTAL_POS;
        out.text_horizontal_pos = static_cast<std::uint8_t>(std::clamp(ovr->dimjust(), 0, 255));
    }
    const std::uint8_t ovr_align =
        static_cast<std::uint8_t>((ovr->dimtih() ? 1u : 0u) | (ovr->dimtoh() ? 2u : 0u));
    const std::uint8_t base_align =
        static_cast<std::uint8_t>((base->dimtih() ? 1u : 0u) | (base->dimtoh() ? 2u : 0u));
    if (ovr_align != base_align) {
        out.mask |= CADF_DIM_OVR_TEXT_ALIGNMENT_FLAGS;
        out.text_alignment_flags = ovr_align;
    }
    const std::uint8_t ovr_sup = static_cast<std::uint8_t>(
        (ovr->dimsd1() ? 1u : 0u) | (ovr->dimsd2() ? 2u : 0u) |
        (ovr->dimse1() ? 4u : 0u) | (ovr->dimse2() ? 8u : 0u));
    const std::uint8_t base_sup = static_cast<std::uint8_t>(
        (base->dimsd1() ? 1u : 0u) | (base->dimsd2() ? 2u : 0u) |
        (base->dimse1() ? 4u : 0u) | (base->dimse2() ? 8u : 0u));
    if (ovr_sup != base_sup) {
        out.mask |= CADF_DIM_OVR_SUPPRESS_FLAGS;
        out.suppress_flags = ovr_sup;
    }

    const std::string ovr_pf =
        ovr->dimpost() != nullptr ? achar_to_utf8(ovr->dimpost()) : std::string{};
    const std::string base_pf =
        base->dimpost() != nullptr ? achar_to_utf8(base->dimpost()) : std::string{};
    if (ovr_pf != base_pf) {
        out.mask |= CADF_DIM_OVR_POST_FIX;
        out_post_fix_storage = ovr_pf;
    }

    if (ovr->dimblk1() != base->dimblk1()) {
        out.mask |= CADF_DIM_OVR_ARROW_BLOCK_1;
        if (auto it = tables.blocks.find(ovr->dimblk1()); it != tables.blocks.end()) {
            out.has_arrow_block_1 = true;
            out.arrow_block_1 = it->second;
        }
    }
    if (ovr->dimblk2() != base->dimblk2()) {
        out.mask |= CADF_DIM_OVR_ARROW_BLOCK_2;
        if (auto it = tables.blocks.find(ovr->dimblk2()); it != tables.blocks.end()) {
            out.has_arrow_block_2 = true;
            out.arrow_block_2 = it->second;
        }
    }
    if (ovr->dimltype() != base->dimltype()) {
        out.mask |= CADF_DIM_OVR_DIM_LINETYPE_ID;
        if (auto it = tables.linetypes.find(ovr->dimltype()); it != tables.linetypes.end()) {
            out.has_dim_linetype_id = true;
            out.dim_linetype_id = it->second;
        }
    }
    if (ovr->dimltex1() != base->dimltex1()) {
        out.mask |= CADF_DIM_OVR_EXT1_LINETYPE_ID;
        if (auto it = tables.linetypes.find(ovr->dimltex1()); it != tables.linetypes.end()) {
            out.has_ext1_linetype_id = true;
            out.ext1_linetype_id = it->second;
        }
    }
    if (ovr->dimltex2() != base->dimltex2()) {
        out.mask |= CADF_DIM_OVR_EXT2_LINETYPE_ID;
        if (auto it = tables.linetypes.find(ovr->dimltex2()); it != tables.linetypes.end()) {
            out.has_ext2_linetype_id = true;
            out.ext2_linetype_id = it->second;
        }
    }
    return out;
}

CadfCommonProps extract_common_props(const AcDbEntity* ent,
                                     std::uint64_t entity_id,
                                     std::uint32_t draw_order,
                                     const ExportTables& tables) {
    CadfCommonProps cp{};
    cp.entity_id = entity_id;
    cp.draw_order = draw_order;

    auto layer_it = tables.layers.find(ent->layerId());
    cp.layer_id = (layer_it != tables.layers.end()) ? layer_it->second : tables.default_layer_id;

    cp.flags = 0;
    if (ent->visibility() == AcDb::kVisible) {
        cp.flags |= CADF_ENTITY_FLAG_VISIBLE;
    }

    const AcCmColor col = ent->color();
    if (col.isByLayer()) {
        cp.flags |= CADF_ENTITY_FLAG_BY_LAYER;
        cp.has_color = false;
    } else if (col.isByBlock()) {
        cp.flags |= CADF_ENTITY_FLAG_BY_BLOCK;
        cp.has_color = true;
        cp.color.tag = CADF_COLOR_BY_BLOCK;
    } else {
        cp.has_color = true;
        cp.color = from_accm_color(col);
    }

    const AcDbObjectId lt_oid = ent->linetypeId();
    if (!lt_oid.isNull() && lt_oid != tables.bylayer_lt_id && lt_oid != tables.byblock_lt_id) {
        auto lt_it = tables.linetypes.find(lt_oid);
        if (lt_it != tables.linetypes.end()) {
            cp.has_linetype_id = true;
            cp.linetype_id = lt_it->second;
        }
    }

    const AcDb::LineWeight lw = ent->lineWeight();
    if (lw != AcDb::kLnWtByLayer) {
        cp.has_lineweight = true;
        cp.lineweight = static_cast<std::int16_t>(lw);
    }

    // CADF v0.1 convention: BY_LAYER indicates any property inherits from layer
    // (unless BY_BLOCK is active on color).
    if (!col.isByBlock() && (col.isByLayer() || !cp.has_linetype_id || !cp.has_lineweight)) {
        cp.flags |= CADF_ENTITY_FLAG_BY_LAYER;
    }

    const double ltscale = ent->linetypeScale();
    if (ltscale > 0.0 && std::fabs(ltscale - 1.0) > 1e-12) {
        cp.has_ltscale = true;
        cp.ltscale = ltscale;
    }

    const AcCmTransparency tr = ent->transparency();
    if (tr.isByAlpha()) {
        cp.has_transparency = true;
        cp.transparency = tr.alpha();
    }

    return cp;
}

std::vector<AcDbObjectId> collect_ordered_entities(AcDbBlockTableRecord* btr) {
    std::vector<AcDbObjectId> result;
    std::unordered_set<AcDbObjectId, ObjectIdHash> seen;

    AcDbSortentsTable* raw_sort = nullptr;
    if (btr->getSortentsTable(raw_sort, AcDb::kForRead, false) == Acad::eOk &&
        raw_sort != nullptr) {
        AcDbObjectPointer<AcDbSortentsTable> sort_tbl;
        sort_tbl.acquire(raw_sort);
        AcDbObjectIdArray sorted_ids;
        if (sort_tbl->getFullDrawOrder(sorted_ids) == Acad::eOk) {
            const std::size_t n = static_cast<std::size_t>(sorted_ids.length());
            result.reserve(n);
            seen.reserve(n);
            for (int i = 0; i < sorted_ids.length(); ++i) {
                const AcDbObjectId& id = sorted_ids[i];
                if (!id.isNull() && seen.insert(id).second) {
                    result.push_back(id);
                }
            }
        }
    }

    AcDbBlockTableRecordIterator* raw_it = nullptr;
    if (btr->newIterator(raw_it) == Acad::eOk && raw_it != nullptr) {
        for (; !raw_it->done(); raw_it->step()) {
            AcDbObjectId id;
            if (raw_it->getEntityId(id) == Acad::eOk && !id.isNull() && seen.insert(id).second) {
                result.push_back(id);
            }
        }
        delete raw_it;
    }
    return result;
}

bool export_space_entities(CadfDoc* doc,
                           const SpaceExportJob& job,
                           ExportTables& tables,
                           std::string& err) {
    AcDbObjectPointer<AcDbBlockTableRecord> btr(job.btr_id, AcDb::kForRead);
    if (btr.openStatus() != Acad::eOk) {
        return true;
    }

    const std::vector<AcDbObjectId> ordered_oids = collect_ordered_entities(btr.object());
    if (ordered_oids.empty()) {
        return true;
    }

    tables.used_entity_ids.reserve(tables.used_entity_ids.size() + ordered_oids.size());

    // Pre-assign EntityIds for all entities in this space so forward cross-entity references
    // (Viewport clip EntityRef, Leader annotation_ref) resolve regardless of draw order.
    std::unordered_map<AcDbObjectId, std::uint64_t, ObjectIdHash> space_eids;
    space_eids.reserve(ordered_oids.size());
    for (const AcDbObjectId& oid : ordered_oids) {
        AcDbObjectPointer<AcDbEntity> ent(oid, AcDb::kForRead);
        if (ent.openStatus() != Acad::eOk || ent->isErased()) {
            continue;
        }
        if (auto* vp = AcDbViewport::cast(ent.object())) {
            if (vp->number() == 1 && !read_entity_id(vp).has_value()) {
                continue;
            }
        }
        space_eids[oid] = tables.alloc_entity_id(ent.object());
    }

    // Per-kind SoA accumulators (flushed in bounded 16384-entity chunks to cap peak RSS).
    static constexpr std::size_t kExportFlushChunkSize = 16384;
    std::vector<CadfCommonProps> pt_cp;
    std::vector<std::array<double, 3>> pt_pos;

    std::vector<CadfCommonProps> ln_cp;
    std::vector<std::array<double, 3>> ln_s, ln_e;

    std::vector<CadfCommonProps> cir_cp;
    std::vector<std::array<double, 3>> cir_c, cir_ext;
    std::vector<double> cir_r;
    std::vector<std::uint8_t> cir_has_ext;

    std::vector<CadfCommonProps> arc_cp;
    std::vector<std::array<double, 3>> arc_c, arc_ext;
    std::vector<double> arc_r, arc_sa, arc_ea;
    std::vector<std::uint8_t> arc_has_ext;

    std::vector<CadfCommonProps> ell_cp;
    std::vector<std::array<double, 3>> ell_c, ell_maj, ell_ext;
    std::vector<double> ell_ratio, ell_sp, ell_ep;
    std::vector<std::uint8_t> ell_has_ext;

    std::vector<CadfCommonProps> p3_cp;
    std::vector<std::uint8_t> p3_closed;
    std::vector<std::uint32_t> p3_voff{0};
    std::vector<std::array<double, 3>> p3_verts;

    std::vector<CadfCommonProps> lw_cp;
    std::vector<std::uint8_t> lw_closed;
    std::vector<double> lw_elev;
    std::vector<std::uint8_t> lw_has_ext;
    std::vector<std::array<double, 3>> lw_ext;
    std::vector<std::uint32_t> lw_voff{0}, lw_boff{0}, lw_woff{0};
    std::vector<std::array<double, 2>> lw_verts;
    std::vector<CadfBulgeEntry> lw_bulges;
    std::vector<CadfWidthEntry> lw_widths;

    std::vector<CadfCommonProps> sp_cp;
    std::vector<std::uint16_t> sp_deg;
    std::vector<std::uint8_t> sp_closed;
    std::vector<std::uint32_t> sp_koff{0}, sp_coff{0}, sp_woff{0};
    std::vector<double> sp_knots, sp_weights;
    std::vector<std::array<double, 3>> sp_cpts;

    std::vector<CadfCommonProps> ha_cp;
    std::vector<std::string> ha_pat_strs;
    std::vector<std::uint8_t> ha_solid;
    std::vector<double> ha_ang, ha_scale, ha_elev;
    std::vector<std::uint8_t> ha_has_ext;
    std::vector<std::array<double, 3>> ha_ext;
    std::vector<std::uint32_t> ha_loff{0}, ha_lvoff{0}, ha_lboff{0};
    std::vector<std::array<double, 2>> ha_lverts;
    std::vector<CadfBulgeEntry> ha_lbulges;

    std::vector<CadfCommonProps> tx_cp;
    std::vector<std::array<double, 3>> tx_pos, tx_apos, tx_ext;
    std::vector<std::uint8_t> tx_has_apos, tx_has_ext;
    std::vector<double> tx_h, tx_rot;
    std::vector<std::string> tx_strs;
    std::vector<std::uint32_t> tx_sids;
    std::vector<std::uint8_t> tx_ha, tx_va;

    std::vector<CadfCommonProps> mt_cp;
    std::vector<std::array<double, 3>> mt_pos, mt_ext;
    std::vector<std::uint8_t> mt_has_ext;
    std::vector<double> mt_w, mt_h, mt_rot;
    std::vector<std::string> mt_strs;
    std::vector<std::uint32_t> mt_sids;
    std::vector<std::uint8_t> mt_att;

    std::vector<CadfCommonProps> bi_cp;
    std::vector<std::uint32_t> bi_bids;
    std::vector<std::array<double, 3>> bi_pos, bi_sc, bi_ext;
    std::vector<double> bi_rot, bi_rsp, bi_csp;
    std::vector<std::uint16_t> bi_rows, bi_cols;
    std::vector<std::uint8_t> bi_has_ext;

    // v0.2 extended entity accumulators
    std::vector<CadfCommonProps> dim_cp;
    std::vector<std::uint32_t> dim_sids;
    std::vector<CadfDimStyleOverrides> dim_ovrs;
    std::vector<std::string> dim_ovr_pf_strs;
    std::vector<std::uint8_t> dim_kinds;
    std::vector<std::array<double, 3>> dim_p1, dim_p2, dim_p3, dim_p4, dim_p5;
    std::vector<double> dim_s1, dim_s2;
    std::vector<std::uint8_t> dim_kflags;
    std::vector<std::uint8_t> dim_has_tm;
    std::vector<std::array<double, 3>> dim_tm;
    std::vector<std::uint8_t> dim_has_to;
    std::vector<std::string> dim_to_strs;
    std::vector<double> dim_trot;
    std::vector<std::uint8_t> dim_att;
    std::vector<std::uint8_t> dim_has_am;
    std::vector<double> dim_am;
    std::vector<std::uint8_t> dim_has_ab;
    std::vector<std::uint32_t> dim_ab;
    std::vector<std::uint8_t> dim_has_ext;
    std::vector<std::array<double, 3>> dim_ext;

    std::vector<CadfCommonProps> vp_cp;
    std::vector<std::array<double, 3>> vp_center, vp_vt, vp_vd;
    std::vector<std::array<double, 2>> vp_vc;
    std::vector<double> vp_w, vp_h, vp_vh, vp_twist, vp_lens, vp_fcz, vp_bcz;
    std::vector<std::int16_t> vp_num;
    std::vector<std::uint32_t> vp_flags;
    std::vector<std::uint8_t> vp_ckind;
    std::vector<std::uint64_t> vp_ceid;
    std::vector<std::uint32_t> vp_lo_off{0};
    std::vector<CadfViewportLayerOverride> vp_los;

    std::vector<CadfCommonProps> ray_cp;
    std::vector<std::array<double, 3>> ray_orig, ray_dir;

    std::vector<CadfCommonProps> xln_cp;
    std::vector<std::array<double, 3>> xln_orig, xln_dir;

    std::vector<CadfCommonProps> ldr_cp;
    std::vector<std::uint32_t> ldr_voff{0};
    std::vector<std::array<double, 3>> ldr_verts;
    std::vector<std::uint32_t> ldr_sids;
    std::vector<CadfDimStyleOverrides> ldr_ovrs;
    std::vector<std::string> ldr_ovr_pf_strs;
    std::vector<std::uint8_t> ldr_has_aref;
    std::vector<std::uint64_t> ldr_aref;
    std::vector<std::uint8_t> ldr_atype, ldr_arrow, ldr_hook, ldr_hookx, ldr_spline;
    std::vector<std::array<double, 3>> ldr_hdir, ldr_ext;
    std::vector<double> ldr_th, ldr_tw;
    std::vector<std::uint8_t> ldr_has_ext;

    std::vector<CadfCommonProps> ml_cp;
    std::vector<std::uint32_t> ml_sids;
    std::vector<std::uint32_t> ml_coff{0};
    std::vector<CadfMLeaderClusterInfo> ml_clusters;
    std::vector<std::uint32_t> ml_lvoff{0};
    std::vector<std::array<double, 3>> ml_lverts;
    std::vector<CadfMLeaderContentInfo> ml_contents;
    std::vector<std::string> ml_content_strs;
    std::vector<double> ml_scales;
    std::vector<std::uint8_t> ml_ltypes, ml_eland, ml_edog, ml_has_ext;
    std::vector<std::array<double, 3>> ml_ext;

    std::vector<CadfCommonProps> tb_cp;
    std::vector<std::uint32_t> tb_sids;
    std::vector<std::array<double, 3>> tb_pos, tb_dir, tb_ext;
    std::vector<std::uint32_t> tb_rows, tb_cols;
    std::vector<std::uint32_t> tb_rhoff{0}, tb_cwoff{0}, tb_celloff{0}, tb_mgoff{0};
    std::vector<double> tb_rh, tb_cw;
    std::vector<std::uint8_t> tb_flow, tb_has_ext;
    std::vector<CadfTableCellInfo> tb_cells;
    std::vector<std::string> tb_cell_strs;
    std::vector<CadfTableCellMergeInfo> tb_merges;

    const bool need_draw_order_call = (cadf_doc_custom_entity_count(doc) > 0);
    std::vector<std::uint64_t> space_draw_order;
    if (need_draw_order_call) {
        space_draw_order.reserve(ordered_oids.size());
    }
    std::uint32_t draw_idx = 0;
    std::size_t buffered_entities = 0;

    auto to_bool_vec = [](const std::vector<std::uint8_t>& src) {
        static_assert(sizeof(bool) == sizeof(std::uint8_t));
        return reinterpret_cast<const bool*>(src.data());
    };

    auto flush_soa_batches = [&]() -> bool {
        if (!pt_cp.empty()) {
            CadfPointBatch b{};
            b.count = pt_cp.size();
            b.common = pt_cp.data();
            b.positions = reinterpret_cast<const double(*)[3]>(pt_pos.data());
            if (cadf_doc_push_points(doc, job.space_id, &b) != CADF_OK) {
                err = last_ffi_err("cadf_doc_push_points");
                return false;
            }
            pt_cp.clear();
            pt_pos.clear();
        }
        if (!ln_cp.empty()) {
            CadfLineBatch b{};
            b.count = ln_cp.size();
            b.common = ln_cp.data();
            b.starts = reinterpret_cast<const double(*)[3]>(ln_s.data());
            b.ends = reinterpret_cast<const double(*)[3]>(ln_e.data());
            if (cadf_doc_push_lines(doc, job.space_id, &b) != CADF_OK) {
                err = last_ffi_err("cadf_doc_push_lines");
                return false;
            }
            ln_cp.clear();
            ln_s.clear();
            ln_e.clear();
        }
        if (!cir_cp.empty()) {
            CadfCircleBatch b{};
            b.count = cir_cp.size();
            b.common = cir_cp.data();
            b.centers = reinterpret_cast<const double(*)[3]>(cir_c.data());
            b.radii = cir_r.data();
            b.has_extrusion = to_bool_vec(cir_has_ext);
            b.extrusions = reinterpret_cast<const double(*)[3]>(cir_ext.data());
            if (cadf_doc_push_circles(doc, job.space_id, &b) != CADF_OK) {
                err = last_ffi_err("cadf_doc_push_circles");
                return false;
            }
            cir_cp.clear();
            cir_c.clear();
            cir_r.clear();
            cir_has_ext.clear();
            cir_ext.clear();
        }
        if (!arc_cp.empty()) {
            CadfArcBatch b{};
            b.count = arc_cp.size();
            b.common = arc_cp.data();
            b.centers = reinterpret_cast<const double(*)[3]>(arc_c.data());
            b.radii = arc_r.data();
            b.start_angles = arc_sa.data();
            b.end_angles = arc_ea.data();
            b.has_extrusion = to_bool_vec(arc_has_ext);
            b.extrusions = reinterpret_cast<const double(*)[3]>(arc_ext.data());
            if (cadf_doc_push_arcs(doc, job.space_id, &b) != CADF_OK) {
                err = last_ffi_err("cadf_doc_push_arcs");
                return false;
            }
            arc_cp.clear();
            arc_c.clear();
            arc_r.clear();
            arc_sa.clear();
            arc_ea.clear();
            arc_has_ext.clear();
            arc_ext.clear();
        }
        if (!ell_cp.empty()) {
            CadfEllipseBatch b{};
            b.count = ell_cp.size();
            b.common = ell_cp.data();
            b.centers = reinterpret_cast<const double(*)[3]>(ell_c.data());
            b.major_axes = reinterpret_cast<const double(*)[3]>(ell_maj.data());
            b.minor_ratios = ell_ratio.data();
            b.start_params = ell_sp.data();
            b.end_params = ell_ep.data();
            b.has_extrusion = to_bool_vec(ell_has_ext);
            b.extrusions = reinterpret_cast<const double(*)[3]>(ell_ext.data());
            if (cadf_doc_push_ellipses(doc, job.space_id, &b) != CADF_OK) {
                err = last_ffi_err("cadf_doc_push_ellipses");
                return false;
            }
            ell_cp.clear();
            ell_c.clear();
            ell_maj.clear();
            ell_ratio.clear();
            ell_sp.clear();
            ell_ep.clear();
            ell_has_ext.clear();
            ell_ext.clear();
        }
        if (!p3_cp.empty()) {
            CadfPolyline3dBatch b{};
            b.count = p3_cp.size();
            b.common = p3_cp.data();
            b.closed = to_bool_vec(p3_closed);
            b.vertex_offsets = p3_voff.data();
            b.vertices = p3_verts.empty()
                             ? nullptr
                             : reinterpret_cast<const double(*)[3]>(p3_verts.data());
            b.vertices_len = p3_verts.size();
            if (cadf_doc_push_polylines(doc, job.space_id, &b) != CADF_OK) {
                err = last_ffi_err("cadf_doc_push_polylines");
                return false;
            }
            p3_cp.clear();
            p3_closed.clear();
            p3_voff.assign(1, 0);
            p3_verts.clear();
        }
        if (!lw_cp.empty()) {
            CadfLwPolylineBatch b{};
            b.count = lw_cp.size();
            b.common = lw_cp.data();
            b.closed = to_bool_vec(lw_closed);
            b.elevations = lw_elev.data();
            b.has_extrusion = to_bool_vec(lw_has_ext);
            b.extrusions = reinterpret_cast<const double(*)[3]>(lw_ext.data());
            b.vertex_offsets = lw_voff.data();
            b.vertices = lw_verts.empty()
                             ? nullptr
                             : reinterpret_cast<const double(*)[2]>(lw_verts.data());
            b.vertices_len = lw_verts.size();
            b.bulge_offsets = lw_bulges.empty() ? nullptr : lw_boff.data();
            b.bulges = lw_bulges.empty() ? nullptr : lw_bulges.data();
            b.bulges_len = lw_bulges.size();
            b.width_offsets = lw_widths.empty() ? nullptr : lw_woff.data();
            b.widths = lw_widths.empty() ? nullptr : lw_widths.data();
            b.widths_len = lw_widths.size();
            if (cadf_doc_push_lwpolylines(doc, job.space_id, &b) != CADF_OK) {
                err = last_ffi_err("cadf_doc_push_lwpolylines");
                return false;
            }
            lw_cp.clear();
            lw_closed.clear();
            lw_elev.clear();
            lw_has_ext.clear();
            lw_ext.clear();
            lw_voff.assign(1, 0);
            lw_boff.assign(1, 0);
            lw_woff.assign(1, 0);
            lw_verts.clear();
            lw_bulges.clear();
            lw_widths.clear();
        }
        if (!sp_cp.empty()) {
            CadfSplineBatch b{};
            b.count = sp_cp.size();
            b.common = sp_cp.data();
            b.degrees = sp_deg.data();
            b.closed = to_bool_vec(sp_closed);
            b.knot_offsets = sp_koff.data();
            b.knots = sp_knots.empty() ? nullptr : sp_knots.data();
            b.knots_len = sp_knots.size();
            b.control_point_offsets = sp_coff.data();
            b.control_points = sp_cpts.empty()
                                   ? nullptr
                                   : reinterpret_cast<const double(*)[3]>(sp_cpts.data());
            b.control_points_len = sp_cpts.size();
            b.weight_offsets = sp_weights.empty() ? nullptr : sp_woff.data();
            b.weights = sp_weights.empty() ? nullptr : sp_weights.data();
            b.weights_len = sp_weights.size();
            if (cadf_doc_push_splines(doc, job.space_id, &b) != CADF_OK) {
                err = last_ffi_err("cadf_doc_push_splines");
                return false;
            }
            sp_cp.clear();
            sp_deg.clear();
            sp_closed.clear();
            sp_koff.assign(1, 0);
            sp_coff.assign(1, 0);
            sp_woff.assign(1, 0);
            sp_knots.clear();
            sp_cpts.clear();
            sp_weights.clear();
        }
        if (!ha_cp.empty()) {
            std::vector<CadfStrView> pat_views;
            pat_views.reserve(ha_pat_strs.size());
            for (const auto& s : ha_pat_strs) {
                pat_views.push_back(cadf_sv(s));
            }
            CadfHatchBatch b{};
            b.count = ha_cp.size();
            b.common = ha_cp.data();
            b.pattern_names = pat_views.data();
            b.solid = to_bool_vec(ha_solid);
            b.angles = ha_ang.data();
            b.scales = ha_scale.data();
            b.elevations = ha_elev.data();
            b.has_extrusion = to_bool_vec(ha_has_ext);
            b.extrusions = reinterpret_cast<const double(*)[3]>(ha_ext.data());
            b.loop_offsets = ha_loff.data();
            b.total_loops = ha_lvoff.size() - 1;
            b.loop_vertex_offsets = ha_lvoff.data();
            b.loop_vertices = ha_lverts.empty()
                                  ? nullptr
                                  : reinterpret_cast<const double(*)[2]>(ha_lverts.data());
            b.loop_vertices_len = ha_lverts.size();
            b.loop_bulge_offsets = ha_lbulges.empty() ? nullptr : ha_lboff.data();
            b.loop_bulges = ha_lbulges.empty() ? nullptr : ha_lbulges.data();
            b.loop_bulges_len = ha_lbulges.size();
            if (cadf_doc_push_hatches(doc, job.space_id, &b) != CADF_OK) {
                err = last_ffi_err("cadf_doc_push_hatches");
                return false;
            }
            ha_cp.clear();
            ha_pat_strs.clear();
            ha_solid.clear();
            ha_ang.clear();
            ha_scale.clear();
            ha_elev.clear();
            ha_has_ext.clear();
            ha_ext.clear();
            ha_loff.assign(1, 0);
            ha_lvoff.assign(1, 0);
            ha_lboff.assign(1, 0);
            ha_lverts.clear();
            ha_lbulges.clear();
        }
        if (!tx_cp.empty()) {
            std::vector<CadfStrView> txt_views;
            txt_views.reserve(tx_strs.size());
            for (const auto& s : tx_strs) {
                txt_views.push_back(cadf_sv(s));
            }
            CadfTextBatch b{};
            b.count = tx_cp.size();
            b.common = tx_cp.data();
            b.positions = reinterpret_cast<const double(*)[3]>(tx_pos.data());
            b.has_align_point = to_bool_vec(tx_has_apos);
            b.align_points = reinterpret_cast<const double(*)[3]>(tx_apos.data());
            b.heights = tx_h.data();
            b.rotations = tx_rot.data();
            b.texts = txt_views.data();
            b.style_ids = tx_sids.data();
            b.h_aligns = tx_ha.data();
            b.v_aligns = tx_va.data();
            b.has_extrusion = to_bool_vec(tx_has_ext);
            b.extrusions = reinterpret_cast<const double(*)[3]>(tx_ext.data());
            if (cadf_doc_push_texts(doc, job.space_id, &b) != CADF_OK) {
                err = last_ffi_err("cadf_doc_push_texts");
                return false;
            }
            tx_cp.clear();
            tx_pos.clear();
            tx_has_apos.clear();
            tx_apos.clear();
            tx_h.clear();
            tx_rot.clear();
            tx_strs.clear();
            tx_sids.clear();
            tx_ha.clear();
            tx_va.clear();
            tx_has_ext.clear();
            tx_ext.clear();
        }
        if (!mt_cp.empty()) {
            std::vector<CadfStrView> mt_views;
            mt_views.reserve(mt_strs.size());
            for (const auto& s : mt_strs) {
                mt_views.push_back(cadf_sv(s));
            }
            CadfMTextBatch b{};
            b.count = mt_cp.size();
            b.common = mt_cp.data();
            b.positions = reinterpret_cast<const double(*)[3]>(mt_pos.data());
            b.widths = mt_w.data();
            b.heights = mt_h.data();
            b.rotations = mt_rot.data();
            b.texts = mt_views.data();
            b.style_ids = mt_sids.data();
            b.attachments = mt_att.data();
            b.has_extrusion = to_bool_vec(mt_has_ext);
            b.extrusions = reinterpret_cast<const double(*)[3]>(mt_ext.data());
            if (cadf_doc_push_mtexts(doc, job.space_id, &b) != CADF_OK) {
                err = last_ffi_err("cadf_doc_push_mtexts");
                return false;
            }
            mt_cp.clear();
            mt_pos.clear();
            mt_w.clear();
            mt_h.clear();
            mt_rot.clear();
            mt_strs.clear();
            mt_sids.clear();
            mt_att.clear();
            mt_has_ext.clear();
            mt_ext.clear();
        }
        if (!bi_cp.empty()) {
            CadfBlockInsertBatch b{};
            b.count = bi_cp.size();
            b.common = bi_cp.data();
            b.block_ids = bi_bids.data();
            b.positions = reinterpret_cast<const double(*)[3]>(bi_pos.data());
            b.scales = reinterpret_cast<const double(*)[3]>(bi_sc.data());
            b.rotations = bi_rot.data();
            b.rows = bi_rows.data();
            b.cols = bi_cols.data();
            b.row_spacings = bi_rsp.data();
            b.col_spacings = bi_csp.data();
            b.has_extrusion = to_bool_vec(bi_has_ext);
            b.extrusions = reinterpret_cast<const double(*)[3]>(bi_ext.data());
            if (cadf_doc_push_block_inserts(doc, job.space_id, &b) != CADF_OK) {
                err = last_ffi_err("cadf_doc_push_block_inserts");
                return false;
            }
            bi_cp.clear();
            bi_bids.clear();
            bi_pos.clear();
            bi_sc.clear();
            bi_rot.clear();
            bi_rows.clear();
            bi_cols.clear();
            bi_rsp.clear();
            bi_csp.clear();
            bi_has_ext.clear();
            bi_ext.clear();
        }
        if (!dim_cp.empty()) {
            std::vector<CadfStrView> to_views;
            to_views.reserve(dim_to_strs.size());
            for (const auto& s : dim_to_strs) {
                to_views.push_back(cadf_sv(s));
            }
            for (std::size_t i = 0; i < dim_ovrs.size(); ++i) {
                if ((dim_ovrs[i].mask & CADF_DIM_OVR_POST_FIX) != 0) {
                    dim_ovrs[i].post_fix = cadf_sv(dim_ovr_pf_strs[i]);
                }
            }
            CadfDimensionBatch b{};
            b.count = dim_cp.size();
            b.common = dim_cp.data();
            b.dim_style_ids = dim_sids.data();
            b.overrides = dim_ovrs.data();
            b.kinds = dim_kinds.data();
            b.p1 = reinterpret_cast<const double(*)[3]>(dim_p1.data());
            b.p2 = reinterpret_cast<const double(*)[3]>(dim_p2.data());
            b.p3 = reinterpret_cast<const double(*)[3]>(dim_p3.data());
            b.p4 = reinterpret_cast<const double(*)[3]>(dim_p4.data());
            b.p5 = reinterpret_cast<const double(*)[3]>(dim_p5.data());
            b.scalar1 = dim_s1.data();
            b.scalar2 = dim_s2.data();
            b.kind_flags = to_bool_vec(dim_kflags);
            b.has_text_midpoint = to_bool_vec(dim_has_tm);
            b.text_midpoints = reinterpret_cast<const double(*)[3]>(dim_tm.data());
            b.has_text_override = to_bool_vec(dim_has_to);
            b.text_overrides = to_views.data();
            b.text_rotations = dim_trot.data();
            b.attachment_points = dim_att.data();
            b.has_actual_measurement = to_bool_vec(dim_has_am);
            b.actual_measurements = dim_am.data();
            b.has_assoc_block_id = to_bool_vec(dim_has_ab);
            b.assoc_block_ids = dim_ab.data();
            b.has_extrusion = to_bool_vec(dim_has_ext);
            b.extrusions = reinterpret_cast<const double(*)[3]>(dim_ext.data());
            if (cadf_doc_push_dimensions(doc, job.space_id, &b) != CADF_OK) {
                err = last_ffi_err("cadf_doc_push_dimensions");
                return false;
            }
            dim_cp.clear();
            dim_sids.clear();
            dim_ovrs.clear();
            dim_ovr_pf_strs.clear();
            dim_kinds.clear();
            dim_p1.clear();
            dim_p2.clear();
            dim_p3.clear();
            dim_p4.clear();
            dim_p5.clear();
            dim_s1.clear();
            dim_s2.clear();
            dim_kflags.clear();
            dim_has_tm.clear();
            dim_tm.clear();
            dim_has_to.clear();
            dim_to_strs.clear();
            dim_trot.clear();
            dim_att.clear();
            dim_has_am.clear();
            dim_am.clear();
            dim_has_ab.clear();
            dim_ab.clear();
            dim_has_ext.clear();
            dim_ext.clear();
        }
        if (!vp_cp.empty()) {
            CadfViewportBatch b{};
            b.count = vp_cp.size();
            b.common = vp_cp.data();
            b.centers = reinterpret_cast<const double(*)[3]>(vp_center.data());
            b.widths = vp_w.data();
            b.heights = vp_h.data();
            b.view_centers = reinterpret_cast<const double(*)[2]>(vp_vc.data());
            b.view_targets = reinterpret_cast<const double(*)[3]>(vp_vt.data());
            b.view_directions = reinterpret_cast<const double(*)[3]>(vp_vd.data());
            b.view_heights = vp_vh.data();
            b.twist_angles = vp_twist.data();
            b.lens_lengths = vp_lens.data();
            b.front_clip_zs = vp_fcz.data();
            b.back_clip_zs = vp_bcz.data();
            b.viewport_numbers = vp_num.data();
            b.status_flags = vp_flags.data();
            b.clip_kinds = vp_ckind.data();
            b.clip_entity_ids = vp_ceid.data();
            b.layer_override_offsets = vp_los.empty() ? nullptr : vp_lo_off.data();
            b.layer_overrides = vp_los.empty() ? nullptr : vp_los.data();
            b.layer_overrides_len = vp_los.size();
            if (cadf_doc_push_viewports(doc, job.space_id, &b) != CADF_OK) {
                err = last_ffi_err("cadf_doc_push_viewports");
                return false;
            }
            vp_cp.clear();
            vp_center.clear();
            vp_w.clear();
            vp_h.clear();
            vp_vc.clear();
            vp_vt.clear();
            vp_vd.clear();
            vp_vh.clear();
            vp_twist.clear();
            vp_lens.clear();
            vp_fcz.clear();
            vp_bcz.clear();
            vp_num.clear();
            vp_flags.clear();
            vp_ckind.clear();
            vp_ceid.clear();
            vp_lo_off.assign(1, 0);
            vp_los.clear();
        }
        if (!ray_cp.empty()) {
            CadfRayBatch b{};
            b.count = ray_cp.size();
            b.common = ray_cp.data();
            b.origins = reinterpret_cast<const double(*)[3]>(ray_orig.data());
            b.directions = reinterpret_cast<const double(*)[3]>(ray_dir.data());
            if (cadf_doc_push_rays(doc, job.space_id, &b) != CADF_OK) {
                err = last_ffi_err("cadf_doc_push_rays");
                return false;
            }
            ray_cp.clear();
            ray_orig.clear();
            ray_dir.clear();
        }
        if (!xln_cp.empty()) {
            CadfXLineBatch b{};
            b.count = xln_cp.size();
            b.common = xln_cp.data();
            b.origins = reinterpret_cast<const double(*)[3]>(xln_orig.data());
            b.directions = reinterpret_cast<const double(*)[3]>(xln_dir.data());
            if (cadf_doc_push_xlines(doc, job.space_id, &b) != CADF_OK) {
                err = last_ffi_err("cadf_doc_push_xlines");
                return false;
            }
            xln_cp.clear();
            xln_orig.clear();
            xln_dir.clear();
        }
        if (!ldr_cp.empty()) {
            for (std::size_t i = 0; i < ldr_ovrs.size(); ++i) {
                if ((ldr_ovrs[i].mask & CADF_DIM_OVR_POST_FIX) != 0) {
                    ldr_ovrs[i].post_fix = cadf_sv(ldr_ovr_pf_strs[i]);
                }
            }
            CadfLeaderBatch b{};
            b.count = ldr_cp.size();
            b.common = ldr_cp.data();
            b.vertex_offsets = ldr_voff.data();
            b.vertices = ldr_verts.empty()
                             ? nullptr
                             : reinterpret_cast<const double(*)[3]>(ldr_verts.data());
            b.vertices_len = ldr_verts.size();
            b.dim_style_ids = ldr_sids.data();
            b.overrides = ldr_ovrs.data();
            b.has_annotation_ref = to_bool_vec(ldr_has_aref);
            b.annotation_refs = ldr_aref.data();
            b.annotation_types = ldr_atype.data();
            b.arrowhead_enabled = to_bool_vec(ldr_arrow);
            b.hookline_enabled = to_bool_vec(ldr_hook);
            b.hookline_positive_x = to_bool_vec(ldr_hookx);
            b.spline_path = to_bool_vec(ldr_spline);
            b.horizontal_dirs = reinterpret_cast<const double(*)[3]>(ldr_hdir.data());
            b.text_heights = ldr_th.data();
            b.text_widths = ldr_tw.data();
            b.has_extrusion = to_bool_vec(ldr_has_ext);
            b.extrusions = reinterpret_cast<const double(*)[3]>(ldr_ext.data());
            if (cadf_doc_push_leaders(doc, job.space_id, &b) != CADF_OK) {
                err = last_ffi_err("cadf_doc_push_leaders");
                return false;
            }
            ldr_cp.clear();
            ldr_voff.assign(1, 0);
            ldr_verts.clear();
            ldr_sids.clear();
            ldr_ovrs.clear();
            ldr_ovr_pf_strs.clear();
            ldr_has_aref.clear();
            ldr_aref.clear();
            ldr_atype.clear();
            ldr_arrow.clear();
            ldr_hook.clear();
            ldr_hookx.clear();
            ldr_spline.clear();
            ldr_hdir.clear();
            ldr_th.clear();
            ldr_tw.clear();
            ldr_has_ext.clear();
            ldr_ext.clear();
        }
        if (!ml_cp.empty()) {
            for (std::size_t i = 0; i < ml_contents.size(); ++i) {
                if (ml_contents[i].kind == CADF_MLEADER_CONTENT_MTEXT) {
                    ml_contents[i].text = cadf_sv(ml_content_strs[i]);
                }
            }
            CadfMLeaderBatch b{};
            b.count = ml_cp.size();
            b.common = ml_cp.data();
            b.style_ids = ml_sids.data();
            b.cluster_offsets = ml_clusters.empty() ? nullptr : ml_coff.data();
            b.clusters = ml_clusters.empty() ? nullptr : ml_clusters.data();
            b.clusters_len = ml_clusters.size();
            const std::size_t total_lines = ml_lvoff.size() - 1;
            b.line_vertex_offsets = total_lines == 0 ? nullptr : ml_lvoff.data();
            b.total_lines = total_lines;
            b.line_vertices = ml_lverts.empty()
                                  ? nullptr
                                  : reinterpret_cast<const double(*)[3]>(ml_lverts.data());
            b.line_vertices_len = ml_lverts.size();
            b.contents = ml_contents.data();
            b.scales = ml_scales.data();
            b.leader_types = ml_ltypes.data();
            b.enable_landing = to_bool_vec(ml_eland);
            b.enable_dogleg = to_bool_vec(ml_edog);
            b.has_extrusion = to_bool_vec(ml_has_ext);
            b.extrusions = reinterpret_cast<const double(*)[3]>(ml_ext.data());
            if (cadf_doc_push_mleaders(doc, job.space_id, &b) != CADF_OK) {
                err = last_ffi_err("cadf_doc_push_mleaders");
                return false;
            }
            ml_cp.clear();
            ml_sids.clear();
            ml_coff.assign(1, 0);
            ml_clusters.clear();
            ml_lvoff.assign(1, 0);
            ml_lverts.clear();
            ml_contents.clear();
            ml_content_strs.clear();
            ml_scales.clear();
            ml_ltypes.clear();
            ml_eland.clear();
            ml_edog.clear();
            ml_has_ext.clear();
            ml_ext.clear();
        }
        if (!tb_cp.empty()) {
            for (std::size_t i = 0; i < tb_cells.size(); ++i) {
                if (tb_cells[i].content_kind == CADF_TABLE_CELL_TEXT) {
                    tb_cells[i].text = cadf_sv(tb_cell_strs[i]);
                }
            }
            CadfTableBatch b{};
            b.count = tb_cp.size();
            b.common = tb_cp.data();
            b.style_ids = tb_sids.data();
            b.positions = reinterpret_cast<const double(*)[3]>(tb_pos.data());
            b.directions = reinterpret_cast<const double(*)[3]>(tb_dir.data());
            b.rows = tb_rows.data();
            b.cols = tb_cols.data();
            b.row_height_offsets = tb_rhoff.data();
            b.row_heights = tb_rh.empty() ? nullptr : tb_rh.data();
            b.row_heights_len = tb_rh.size();
            b.col_width_offsets = tb_cwoff.data();
            b.col_widths = tb_cw.empty() ? nullptr : tb_cw.data();
            b.col_widths_len = tb_cw.size();
            b.flow_directions = tb_flow.data();
            b.cell_offsets = tb_cells.empty() ? nullptr : tb_celloff.data();
            b.cells = tb_cells.empty() ? nullptr : tb_cells.data();
            b.cells_len = tb_cells.size();
            b.merge_offsets = tb_merges.empty() ? nullptr : tb_mgoff.data();
            b.merges = tb_merges.empty() ? nullptr : tb_merges.data();
            b.merges_len = tb_merges.size();
            b.has_extrusion = to_bool_vec(tb_has_ext);
            b.extrusions = reinterpret_cast<const double(*)[3]>(tb_ext.data());
            if (cadf_doc_push_tables(doc, job.space_id, &b) != CADF_OK) {
                err = last_ffi_err("cadf_doc_push_tables");
                return false;
            }
            tb_cp.clear();
            tb_sids.clear();
            tb_pos.clear();
            tb_dir.clear();
            tb_rows.clear();
            tb_cols.clear();
            tb_rhoff.assign(1, 0);
            tb_cwoff.assign(1, 0);
            tb_celloff.assign(1, 0);
            tb_mgoff.assign(1, 0);
            tb_rh.clear();
            tb_cw.clear();
            tb_flow.clear();
            tb_cells.clear();
            tb_cell_strs.clear();
            tb_merges.clear();
            tb_has_ext.clear();
            tb_ext.clear();
        }
        buffered_entities = 0;
        return true;
    };

    for (const AcDbObjectId& oid : ordered_oids) {
        AcDbObjectPointer<AcDbEntity> ent(oid, AcDb::kForRead);
        if (ent.openStatus() != Acad::eOk || ent->isErased()) {
            continue;
        }
        if (auto* vp_check = AcDbViewport::cast(ent.object())) {
            if (vp_check->number() == 1 && !read_entity_id(vp_check).has_value()) {
                continue;
            }
        }

        auto eid_it = space_eids.find(oid);
        const std::uint64_t eid =
            (eid_it != space_eids.end()) ? eid_it->second : tables.alloc_entity_id(ent.object());
        const CadfCommonProps cp = extract_common_props(ent.object(), eid, draw_idx, tables);
        bool handled = false;

        if (auto* pt = AcDbPoint::cast(ent.object())) {
            const AcGePoint3d p = pt->position();
            pt_cp.push_back(cp);
            pt_pos.push_back({p.x, p.y, p.z});
            handled = true;
        } else if (auto* ln = AcDbLine::cast(ent.object())) {
            const AcGePoint3d s = ln->startPoint();
            const AcGePoint3d e = ln->endPoint();
            ln_cp.push_back(cp);
            ln_s.push_back({s.x, s.y, s.z});
            ln_e.push_back({e.x, e.y, e.z});
            handled = true;
        } else if (auto* cir = AcDbCircle::cast(ent.object())) {
            const AcGePoint3d c = cir->center();
            std::array<double, 3> ext{};
            const bool he = normalize_extrusion(cir->normal(), ext);
            cir_cp.push_back(cp);
            cir_c.push_back({c.x, c.y, c.z});
            cir_r.push_back(cir->radius());
            cir_has_ext.push_back(he ? 1 : 0);
            cir_ext.push_back(ext);
            handled = true;
        } else if (auto* arc = AcDbArc::cast(ent.object())) {
            const AcGePoint3d c = arc->center();
            std::array<double, 3> ext{};
            const bool he = normalize_extrusion(arc->normal(), ext);
            arc_cp.push_back(cp);
            arc_c.push_back({c.x, c.y, c.z});
            arc_r.push_back(arc->radius());
            arc_sa.push_back(arc->startAngle());
            arc_ea.push_back(arc->endAngle());
            arc_has_ext.push_back(he ? 1 : 0);
            arc_ext.push_back(ext);
            handled = true;
        } else if (auto* ell = AcDbEllipse::cast(ent.object())) {
            const AcGePoint3d c = ell->center();
            const AcGeVector3d maj = ell->majorAxis();
            std::array<double, 3> ext{};
            const bool he = normalize_extrusion(ell->normal(), ext);
            double sp = 0.0;
            double ep = 0.0;
            ell->getStartParam(sp);
            ell->getEndParam(ep);
            ell_cp.push_back(cp);
            ell_c.push_back({c.x, c.y, c.z});
            ell_maj.push_back({maj.x, maj.y, maj.z});
            ell_ratio.push_back(ell->radiusRatio());
            ell_sp.push_back(sp);
            ell_ep.push_back(ep);
            ell_has_ext.push_back(he ? 1 : 0);
            ell_ext.push_back(ext);
            handled = true;
        } else if (auto* p3 = AcDb3dPolyline::cast(ent.object())) {
            AcDbObjectIterator* vit = p3->vertexIterator();
            if (vit != nullptr) {
                for (; !vit->done(); vit->step()) {
                    AcDbObjectPointer<AcDb3dPolylineVertex> v(vit->objectId(), AcDb::kForRead);
                    if (v.openStatus() == Acad::eOk) {
                        const AcGePoint3d p = v->position();
                        p3_verts.push_back({p.x, p.y, p.z});
                    }
                }
                delete vit;
            }
            p3_cp.push_back(cp);
            p3_closed.push_back(p3->isClosed() ? 1 : 0);
            p3_voff.push_back(static_cast<std::uint32_t>(p3_verts.size()));
            handled = true;
        } else if (auto* pl = AcDbPolyline::cast(ent.object())) {
            const unsigned int n = pl->numVerts();
            for (unsigned int k = 0; k < n; ++k) {
                AcGePoint2d p2;
                pl->getPointAt(k, p2);
                lw_verts.push_back({p2.x, p2.y});

                double bulge = 0.0;
                if (pl->getBulgeAt(k, bulge) == Acad::eOk && std::fabs(bulge) > 1e-12) {
                    lw_bulges.push_back(CadfBulgeEntry{static_cast<std::uint32_t>(k), bulge});
                }
                double sw = 0.0, ew = 0.0;
                if (pl->getWidthsAt(k, sw, ew) == Acad::eOk &&
                    (std::fabs(sw) > 1e-12 || std::fabs(ew) > 1e-12)) {
                    lw_widths.push_back(CadfWidthEntry{static_cast<std::uint32_t>(k), sw, ew});
                }
            }
            std::array<double, 3> ext{};
            const bool he = normalize_extrusion(pl->normal(), ext);
            lw_cp.push_back(cp);
            lw_closed.push_back(pl->isClosed() ? 1 : 0);
            lw_elev.push_back(pl->elevation());
            lw_has_ext.push_back(he ? 1 : 0);
            lw_ext.push_back(ext);
            lw_voff.push_back(static_cast<std::uint32_t>(lw_verts.size()));
            lw_boff.push_back(static_cast<std::uint32_t>(lw_bulges.size()));
            lw_woff.push_back(static_cast<std::uint32_t>(lw_widths.size()));
            handled = true;
        } else if (auto* p2 = AcDb2dPolyline::cast(ent.object())) {
            std::uint32_t k = 0;
            AcDbObjectIterator* vit = p2->vertexIterator();
            if (vit != nullptr) {
                for (; !vit->done(); vit->step()) {
                    AcDbObjectPointer<AcDb2dVertex> v(vit->objectId(), AcDb::kForRead);
                    if (v.openStatus() == Acad::eOk) {
                        const AcGePoint3d p = v->position();
                        lw_verts.push_back({p.x, p.y});
                        if (std::fabs(v->bulge()) > 1e-12) {
                            lw_bulges.push_back(CadfBulgeEntry{k, v->bulge()});
                        }
                        if (std::fabs(v->startWidth()) > 1e-12 ||
                            std::fabs(v->endWidth()) > 1e-12) {
                            lw_widths.push_back(
                                CadfWidthEntry{k, v->startWidth(), v->endWidth()});
                        }
                        ++k;
                    }
                }
                delete vit;
            }
            std::array<double, 3> ext{};
            const bool he = normalize_extrusion(p2->normal(), ext);
            lw_cp.push_back(cp);
            lw_closed.push_back(p2->isClosed() ? 1 : 0);
            lw_elev.push_back(p2->elevation());
            lw_has_ext.push_back(he ? 1 : 0);
            lw_ext.push_back(ext);
            lw_voff.push_back(static_cast<std::uint32_t>(lw_verts.size()));
            lw_boff.push_back(static_cast<std::uint32_t>(lw_bulges.size()));
            lw_woff.push_back(static_cast<std::uint32_t>(lw_widths.size()));
            handled = true;
        } else if (auto* sp = AcDbSpline::cast(ent.object())) {
            int degree = 3;
            Adesk::Boolean rational = Adesk::kFalse;
            Adesk::Boolean closed = Adesk::kFalse;
            Adesk::Boolean periodic = Adesk::kFalse;
            AcGePoint3dArray cpts;
            AcGeDoubleArray knots;
            AcGeDoubleArray weights;
            double ctol = 0.0, ktol = 0.0;
            if (sp->getNurbsData(
                    degree, rational, closed, periodic, cpts, knots, weights, ctol, ktol) ==
                Acad::eOk) {
                for (int i = 0; i < cpts.length(); ++i) {
                    sp_cpts.push_back({cpts[i].x, cpts[i].y, cpts[i].z});
                }
                for (int i = 0; i < knots.length(); ++i) {
                    sp_knots.push_back(knots[i]);
                }
                if (rational && weights.length() == cpts.length()) {
                    for (int i = 0; i < weights.length(); ++i) {
                        sp_weights.push_back(weights[i]);
                    }
                }
                sp_cp.push_back(cp);
                sp_deg.push_back(static_cast<std::uint16_t>(degree));
                sp_closed.push_back((closed || periodic) ? 1 : 0);
                sp_koff.push_back(static_cast<std::uint32_t>(sp_knots.size()));
                sp_coff.push_back(static_cast<std::uint32_t>(sp_cpts.size()));
                sp_woff.push_back(static_cast<std::uint32_t>(sp_weights.size()));
                handled = true;
            }
        } else if (auto* ha = AcDbHatch::cast(ent.object())) {
            const int nloops = ha->numLoops();
            int exported_loops = 0;
            for (int li = 0; li < nloops; ++li) {
                const Adesk::Int32 ltype = ha->loopTypeAt(li);
                if ((ltype & AcDbHatch::kPolyline) != 0) {
                    Adesk::Int32 out_type = 0;
                    AcGePoint2dArray pts;
                    AcGeDoubleArray bulges;
                    if (ha->getLoopAt(li, out_type, pts, bulges) == Acad::eOk && pts.length() >= 2) {
                        int nverts = pts.length();
                        // Strip duplicate closing vertex if last == first and last bulge == 0.
                        AcGeTol eq_tol;
                        eq_tol.setEqualPoint(1e-12);
                        if (nverts > 2 &&
                            pts[0].isEqualTo(pts[nverts - 1], eq_tol) &&
                            (bulges.length() < nverts || std::fabs(bulges[nverts - 1]) <= 1e-12)) {
                            --nverts;
                        }
                        for (int k = 0; k < nverts; ++k) {
                            ha_lverts.push_back({pts[k].x, pts[k].y});
                            if (k < bulges.length() && std::fabs(bulges[k]) > 1e-12) {
                                ha_lbulges.push_back(
                                    CadfBulgeEntry{static_cast<std::uint32_t>(k), bulges[k]});
                            }
                        }
                        ha_lvoff.push_back(static_cast<std::uint32_t>(ha_lverts.size()));
                        ha_lboff.push_back(static_cast<std::uint32_t>(ha_lbulges.size()));
                        ++exported_loops;
                    }
                } else {
                    Adesk::Int32 out_type = 0;
                    AcGeVoidPointerArray edge_ptrs;
                    AcGeIntArray edge_types;
                    if (ha->getLoopAt(li, out_type, edge_ptrs, edge_types) == Acad::eOk &&
                        edge_ptrs.length() > 0) {
                        std::uint32_t vidx = 0;
                        for (int ei = 0; ei < edge_ptrs.length(); ++ei) {
                            if (edge_types[ei] == AcDbHatch::kLine) {
                                const auto* seg =
                                    static_cast<const AcGeLineSeg2d*>(edge_ptrs[ei]);
                                if (seg != nullptr) {
                                    const AcGePoint2d sp2 = seg->startPoint();
                                    ha_lverts.push_back({sp2.x, sp2.y});
                                    ++vidx;
                                }
                            } else if (edge_types[ei] == AcDbHatch::kCirArc) {
                                const auto* arc2 =
                                    static_cast<const AcGeCircArc2d*>(edge_ptrs[ei]);
                                if (arc2 != nullptr) {
                                    const AcGePoint2d sp2 = arc2->startPoint();
                                    double sweep = arc2->endAng() - arc2->startAng();
                                    if (arc2->isClockWise()) {
                                        sweep = -sweep;
                                    }
                                    const double bulge = std::tan(sweep * 0.25);
                                    ha_lverts.push_back({sp2.x, sp2.y});
                                    if (std::fabs(bulge) > 1e-12) {
                                        ha_lbulges.push_back(CadfBulgeEntry{vidx, bulge});
                                    }
                                    ++vidx;
                                }
                            }
                        }
                        if (vidx >= 2) {
                            ha_lvoff.push_back(static_cast<std::uint32_t>(ha_lverts.size()));
                            ha_lboff.push_back(static_cast<std::uint32_t>(ha_lbulges.size()));
                            ++exported_loops;
                        }
                    }
                }
            }
            if (exported_loops > 0) {
                std::array<double, 3> ext{};
                const bool he = normalize_extrusion(ha->normal(), ext);
                const bool solid = ha->isSolidFill();
                std::string pat_name = achar_to_utf8(ha->patternName());
                if (pat_name.empty()) {
                    pat_name = solid ? "SOLID" : "ANSI31";
                }
                ha_cp.push_back(cp);
                ha_pat_strs.push_back(std::move(pat_name));
                ha_solid.push_back(solid ? 1 : 0);
                ha_ang.push_back(solid ? 0.0 : ha->patternAngle());
                ha_scale.push_back(solid ? 1.0 : (ha->patternScale() > 0.0 ? ha->patternScale() : 1.0));
                ha_elev.push_back(ha->elevation());
                ha_has_ext.push_back(he ? 1 : 0);
                ha_ext.push_back(ext);
                ha_loff.push_back(static_cast<std::uint32_t>(ha_lvoff.size() - 1));
                handled = true;
            }
        } else if (auto* tx = AcDbText::cast(ent.object())) {
            const AcGePoint3d p = tx->position();
            const AcGePoint3d ap = tx->alignmentPoint();
            const std::uint8_t ha_code = static_cast<std::uint8_t>(tx->horizontalMode());
            const std::uint8_t va_code = static_cast<std::uint8_t>(tx->verticalMode());
            const bool has_ap = (ha_code != 0 || va_code != 0);

            ACHAR* raw_str = tx->textString();
            std::string str = achar_to_utf8(raw_str);
            if (raw_str != nullptr) {
                acutDelString(raw_str);
            }

            std::array<double, 3> ext{};
            const bool he = normalize_extrusion(tx->normal(), ext);
            auto st_it = tables.text_styles.find(tx->textStyle());
            const std::uint32_t sid =
                (st_it != tables.text_styles.end()) ? st_it->second : tables.default_style_id;

            tx_cp.push_back(cp);
            tx_pos.push_back({p.x, p.y, p.z});
            tx_has_apos.push_back(has_ap ? 1 : 0);
            tx_apos.push_back({ap.x, ap.y, ap.z});
            tx_h.push_back(tx->height());
            tx_rot.push_back(tx->rotation());
            tx_strs.push_back(std::move(str));
            tx_sids.push_back(sid);
            tx_ha.push_back(ha_code);
            tx_va.push_back(va_code);
            tx_has_ext.push_back(he ? 1 : 0);
            tx_ext.push_back(ext);
            handled = true;
        } else if (auto* mt = AcDbMText::cast(ent.object())) {
            const AcGePoint3d p = mt->location();
            ACHAR* raw_str = mt->contents();
            std::string str = achar_to_utf8(raw_str);
            if (raw_str != nullptr) {
                acutDelString(raw_str);
            }

            std::array<double, 3> ext{};
            const bool he = normalize_extrusion(mt->normal(), ext);
            auto st_it = tables.text_styles.find(mt->textStyle());
            const std::uint32_t sid =
                (st_it != tables.text_styles.end()) ? st_it->second : tables.default_style_id;

            mt_cp.push_back(cp);
            mt_pos.push_back({p.x, p.y, p.z});
            mt_w.push_back(mt->width() >= 0.0 ? mt->width() : 0.0);
            mt_h.push_back(mt->textHeight() >= 0.0 ? mt->textHeight() : 0.0);
            mt_rot.push_back(mt->rotation());
            mt_strs.push_back(std::move(str));
            mt_sids.push_back(sid);
            mt_att.push_back(static_cast<std::uint8_t>(mt->attachment()));
            mt_has_ext.push_back(he ? 1 : 0);
            mt_ext.push_back(ext);
            handled = true;
        } else if (auto* tbl = AcDbTable::cast(ent.object())) {
            // CRITICAL: Check AcDbTable BEFORE AcDbBlockReference (AcDbTable inherits AcDbBlockReference).
            const std::uint32_t nrows = static_cast<std::uint32_t>(tbl->numRows());
            const std::uint32_t ncols = static_cast<std::uint32_t>(tbl->numColumns());
            if (nrows >= 1 && ncols >= 1 &&
                static_cast<std::uint64_t>(nrows) * static_cast<std::uint64_t>(ncols) <= 1000000ULL) {
                auto ts_it = tables.table_styles.find(tbl->tableStyle());
                const std::uint32_t tsid =
                    (ts_it != tables.table_styles.end()) ? ts_it->second : tables.default_table_style_id;
                const AcGePoint3d pos = tbl->position();
                AcGeVector3d dir = tbl->direction();
                if (dir.length() <= 1e-12) {
                    dir = AcGeVector3d::kXAxis;
                }
                std::array<double, 3> ext{};
                const bool he = normalize_extrusion(tbl->normal(), ext);

                for (std::uint32_t r = 0; r < nrows; ++r) {
                    tb_rh.push_back(finite_pos(tbl->rowHeight(static_cast<int>(r)), 1.0));
                }
                for (std::uint32_t c = 0; c < ncols; ++c) {
                    tb_cw.push_back(finite_pos(tbl->columnWidth(static_cast<int>(c)), 1.0));
                }

                for (std::uint32_t r = 0; r < nrows; ++r) {
                    for (std::uint32_t c = 0; c < ncols; ++c) {
                        const int ri = static_cast<int>(r);
                        const int ci = static_cast<int>(c);

                        int minR = ri, maxR = ri, minC = ci, maxC = ci;
                        if (tbl->isMergedCell(ri, ci, &minR, &maxR, &minC, &maxC)) {
                            if (ri == minR && ci == minC && maxR >= minR && maxC >= minC) {
                                CadfTableCellMergeInfo mg{};
                                mg.top_row = static_cast<std::uint32_t>(minR);
                                mg.bottom_row = static_cast<std::uint32_t>(maxR);
                                mg.left_col = static_cast<std::uint32_t>(minC);
                                mg.right_col = static_cast<std::uint32_t>(maxC);
                                tb_merges.push_back(mg);
                            }
                            if (ri != minR || ci != minC) {
                                continue;
                            }
                        }

                        CadfTableCellInfo cell{};
                        cell.row = r;
                        cell.col = c;
                        cell.content_kind = CADF_TABLE_CELL_EMPTY;
                        cell.alignment = static_cast<std::uint8_t>(
                            std::clamp(static_cast<int>(tbl->alignment(ri, ci)), 1, 9));
                        switch (tbl->textRotation(ri, ci)) {
                            case AcDb::kDegrees090: cell.rotation = 1.5707963267948966; break;
                            case AcDb::kDegrees180: cell.rotation = 3.1415926535897932; break;
                            case AcDb::kDegrees270: cell.rotation = 4.7123889803846899; break;
                            default: cell.rotation = 0.0; break;
                        }

                        std::string cell_txt;
                        const AcDb::CellType ctype = tbl->cellType(ri, ci);
                        if (ctype == AcDb::kBlockCell) {
                            const AcDbObjectId boid = tbl->blockTableRecordId(ri, ci);
                            auto bit = tables.blocks.find(boid);
                            if (bit != tables.blocks.end()) {
                                cell.content_kind = CADF_TABLE_CELL_BLOCK;
                                cell.block_id = bit->second;
                                cell.block_scale = finite_pos(tbl->blockScale(ri, ci), 1.0);
                                cell.block_rotation = finite_or(tbl->blockRotation(ri, ci), 0.0);
                                cell.block_auto_fit = tbl->isAutoScale(ri, ci);
                            }
                        } else {
                            cell_txt = take_achar_utf8(tbl->textString(ri, ci));
                            if (!cell_txt.empty()) {
                                cell.content_kind = CADF_TABLE_CELL_TEXT;
                            }
                        }

                        const auto tsd_it = tables.table_style_defaults.find(tbl->tableStyle());
                        const TableStyleDefaults* tsd =
                            (tsd_it != tables.table_style_defaults.end()) ? &tsd_it->second : nullptr;
                        auto same_cadf_color = [](const CadfColor& a, const CadfColor& b) {
                            return a.tag == b.tag && a.r == b.r && a.g == b.g && a.b == b.b;
                        };
                        double row_default_th = 0.0;
                        if (tsd != nullptr) {
                            if (r == 0 && !tsd->title_suppressed) {
                                row_default_th = tsd->title_text_height;
                            } else if ((r == 1 && !tsd->title_suppressed && !tsd->header_suppressed) ||
                                       (r == 0 && tsd->title_suppressed && !tsd->header_suppressed)) {
                                row_default_th = tsd->header_text_height;
                            } else {
                                row_default_th = tsd->data_text_height;
                            }
                        }

                        if (auto st_it = tables.text_styles.find(tbl->textStyle(ri, ci));
                            st_it != tables.text_styles.end()) {
                            if (tsd == nullptr || st_it->second != tsd->text_style_id) {
                                cell.has_text_style_id = true;
                                cell.text_style_id = st_it->second;
                            }
                        }
                        const double th = tbl->textHeight(ri, ci);
                        if (std::isfinite(th) && th > 0.0) {
                            if (tsd == nullptr || std::fabs(th - row_default_th) > 1e-9) {
                                cell.has_text_height = true;
                                cell.text_height = th;
                            }
                        }
                        const AcCmColor tc = tbl->contentColor(ri, ci);
                        if (!tc.isByLayer()) {
                            const CadfColor c_tc = from_accm_color(tc);
                            if (tsd == nullptr || !same_cadf_color(c_tc, tsd->text_color)) {
                                cell.has_text_color = true;
                                cell.text_color = c_tc;
                            }
                        }
                        if (!tbl->isBackgroundColorNone(ri, ci)) {
                            cell.has_background_color = true;
                            cell.background_color = from_accm_color(tbl->backgroundColor(ri, ci));
                        }

                        std::uint8_t bmask = 0;
                        if (table_cell_grid_visibility(tbl, ri, ci, AcDb::kTopMask) == AcDb::kVisible) bmask |= 1u;
                        if (table_cell_grid_visibility(tbl, ri, ci, AcDb::kRightMask) == AcDb::kVisible) bmask |= 2u;
                        if (table_cell_grid_visibility(tbl, ri, ci, AcDb::kBottomMask) == AcDb::kVisible) bmask |= 4u;
                        if (table_cell_grid_visibility(tbl, ri, ci, AcDb::kLeftMask) == AcDb::kVisible) bmask |= 8u;
                        cell.border_mask = bmask;

                        const AcCmColor bc = table_cell_grid_color(tbl, ri, ci, AcDb::kTopMask);
                        if (!bc.isByLayer() && !bc.isByBlock()) {
                            const CadfColor c_bc = from_accm_color(bc);
                            if (tsd == nullptr || !same_cadf_color(c_bc, tsd->grid_color)) {
                                cell.has_border_color = true;
                                cell.border_color = c_bc;
                            }
                        }
                        const AcDb::LineWeight blw = table_cell_grid_lineweight(tbl, ri, ci, AcDb::kTopMask);
                        if (blw != AcDb::kLnWtByLayer && blw != AcDb::kLnWtByBlock) {
                            cell.has_border_lineweight = true;
                            cell.border_lineweight = static_cast<std::int16_t>(blw);
                        }

                        const bool non_default =
                            cell.content_kind != CADF_TABLE_CELL_EMPTY ||
                            cell.has_text_color || cell.has_background_color ||
                            cell.has_border_color || cell.has_border_lineweight ||
                            bmask != 0x0F;
                        if (non_default) {
                            tb_cells.push_back(cell);
                            tb_cell_strs.push_back(std::move(cell_txt));
                        }
                    }
                }

                tb_cp.push_back(cp);
                tb_sids.push_back(tsid);
                tb_pos.push_back({pos.x, pos.y, pos.z});
                tb_dir.push_back({dir.x, dir.y, dir.z});
                tb_rows.push_back(nrows);
                tb_cols.push_back(ncols);
                tb_rhoff.push_back(static_cast<std::uint32_t>(tb_rh.size()));
                tb_cwoff.push_back(static_cast<std::uint32_t>(tb_cw.size()));
                tb_flow.push_back(tbl->flowDirection() == AcDb::kBtoT ? 1 : 0);
                tb_celloff.push_back(static_cast<std::uint32_t>(tb_cells.size()));
                tb_mgoff.push_back(static_cast<std::uint32_t>(tb_merges.size()));
                tb_has_ext.push_back(he ? 1 : 0);
                tb_ext.push_back(ext);
                handled = true;
            }
        } else if (auto* mins = AcDbMInsertBlock::cast(ent.object())) {
            auto blk_it = tables.blocks.find(mins->blockTableRecord());
            if (blk_it != tables.blocks.end()) {
                const AcGePoint3d p = mins->position();
                const AcGeScale3d sc = mins->scaleFactors();
                std::array<double, 3> ext{};
                const bool he = normalize_extrusion(mins->normal(), ext);
                bi_cp.push_back(cp);
                bi_bids.push_back(blk_it->second);
                bi_pos.push_back({p.x, p.y, p.z});
                bi_sc.push_back({sc.sx, sc.sy, sc.sz});
                bi_rot.push_back(mins->rotation());
                bi_rows.push_back(mins->rows() >= 1 ? mins->rows() : 1);
                bi_cols.push_back(mins->columns() >= 1 ? mins->columns() : 1);
                bi_rsp.push_back(mins->rowSpacing());
                bi_csp.push_back(mins->columnSpacing());
                bi_has_ext.push_back(he ? 1 : 0);
                bi_ext.push_back(ext);
                handled = true;
            }
        } else if (auto* bref = AcDbBlockReference::cast(ent.object())) {
            auto blk_it = tables.blocks.find(bref->blockTableRecord());
            if (blk_it != tables.blocks.end()) {
                const AcGePoint3d p = bref->position();
                const AcGeScale3d sc = bref->scaleFactors();
                std::array<double, 3> ext{};
                const bool he = normalize_extrusion(bref->normal(), ext);
                bi_cp.push_back(cp);
                bi_bids.push_back(blk_it->second);
                bi_pos.push_back({p.x, p.y, p.z});
                bi_sc.push_back({sc.sx, sc.sy, sc.sz});
                bi_rot.push_back(bref->rotation());
                bi_rows.push_back(1);
                bi_cols.push_back(1);
                bi_rsp.push_back(0.0);
                bi_csp.push_back(0.0);
                bi_has_ext.push_back(he ? 1 : 0);
                bi_ext.push_back(ext);
                handled = true;
            }
        } else if (auto* dim = AcDbDimension::cast(ent.object())) {
            std::uint8_t dkind = 255;
            std::array<double, 3> p1{0.0, 0.0, 0.0}, p2{0.0, 0.0, 0.0}, p3{0.0, 0.0, 0.0},
                p4{0.0, 0.0, 0.0}, p5{0.0, 0.0, 0.0};
            double s1 = 0.0, s2 = 0.0;
            bool kflag = false;

            auto pt3 = [](const AcGePoint3d& p) { return std::array<double, 3>{p.x, p.y, p.z}; };

            if (auto* rd = AcDbRotatedDimension::cast(dim)) {
                dkind = CADF_DIM_KIND_LINEAR;
                p1 = pt3(rd->xLine1Point());
                p2 = pt3(rd->xLine2Point());
                p3 = pt3(rd->dimLinePoint());
                s1 = finite_or(rd->rotation(), 0.0);
                s2 = finite_or(rd->oblique(), 0.0);
            } else if (auto* ad = AcDbAlignedDimension::cast(dim)) {
                dkind = CADF_DIM_KIND_ALIGNED;
                p1 = pt3(ad->xLine1Point());
                p2 = pt3(ad->xLine2Point());
                p3 = pt3(ad->dimLinePoint());
                s2 = finite_or(ad->oblique(), 0.0);
            } else if (auto* a2 = AcDb2LineAngularDimension::cast(dim)) {
                dkind = CADF_DIM_KIND_ANGULAR;
                p1 = pt3(a2->xLine1Start());
                p2 = pt3(a2->xLine1End());
                p3 = pt3(a2->xLine2Start());
                p4 = pt3(a2->xLine2End());
                p5 = pt3(a2->arcPoint());
            } else if (auto* a3 = AcDb3PointAngularDimension::cast(dim)) {
                dkind = CADF_DIM_KIND_ANGULAR_3P;
                p1 = pt3(a3->centerPoint());
                p2 = pt3(a3->xLine1Point());
                p3 = pt3(a3->xLine2Point());
                p4 = pt3(a3->arcPoint());
            } else if (auto* dd = AcDbDiametricDimension::cast(dim)) {
                dkind = CADF_DIM_KIND_DIAMETER;
                p1 = pt3(dd->chordPoint());
                p2 = pt3(dd->farChordPoint());
                s1 = finite_or(dd->leaderLength(), 0.0);
            } else if (auto* rad = AcDbRadialDimension::cast(dim)) {
                dkind = CADF_DIM_KIND_RADIUS;
                p1 = pt3(rad->center());
                p2 = pt3(rad->chordPoint());
                s1 = finite_or(rad->leaderLength(), 0.0);
            } else if (auto* od = AcDbOrdinateDimension::cast(dim)) {
                dkind = CADF_DIM_KIND_ORDINATE;
                p1 = pt3(od->definingPoint());
                p2 = pt3(od->leaderEndPoint());
                p3 = pt3(od->origin());
                kflag = od->isUsingXAxis() != Adesk::kFalse;
            } else if (auto* arcd = AcDbArcDimension::cast(dim)) {
                dkind = CADF_DIM_KIND_ARC_LENGTH;
                p1 = pt3(arcd->centerPoint());
                p2 = pt3(arcd->xLine1Point());
                p3 = pt3(arcd->xLine2Point());
                p4 = pt3(arcd->arcPoint());
                kflag = arc_dim_is_partial(arcd);
            }

            if (dkind != 255) {
                const AcDbObjectId ds_oid = dim->dimensionStyle();
                auto ds_it = tables.dim_styles.find(ds_oid);
                const std::uint32_t dsid =
                    (ds_it != tables.dim_styles.end()) ? ds_it->second : tables.default_dim_style_id;

                std::string ovr_pf;
                CadfDimStyleOverrides ovr{};
                AcDbDimStyleTableRecord* ovr_rec = new AcDbDimStyleTableRecord();
                if (dim->getDimstyleData(ovr_rec) == Acad::eOk && ovr_rec != nullptr) {
                    ovr = extract_dim_style_overrides(ovr_rec, ds_oid, tables, ovr_pf);
                }
                delete ovr_rec;

                const bool has_tm = !dim->isUsingDefaultTextPosition();
                const AcGePoint3d tm = dim->textPosition();
                std::string to_str = take_achar_utf8(dim->dimensionText());
                const bool has_to = !to_str.empty();
                double meas = 0.0;
                const bool has_am =
                    (const_cast<AcDbDimension*>(dim)->measurement(meas) == Acad::eOk) &&
                    std::isfinite(meas);
                bool has_ab = false;
                std::uint32_t ab_id = 0;
                if (auto bit = tables.blocks.find(dim->dimBlockId()); bit != tables.blocks.end()) {
                    has_ab = true;
                    ab_id = bit->second;
                }
                std::array<double, 3> ext{};
                const bool he = normalize_extrusion(dim->normal(), ext);

                dim_cp.push_back(cp);
                dim_sids.push_back(dsid);
                dim_ovrs.push_back(ovr);
                dim_ovr_pf_strs.push_back(std::move(ovr_pf));
                dim_kinds.push_back(dkind);
                dim_p1.push_back(p1);
                dim_p2.push_back(p2);
                dim_p3.push_back(p3);
                dim_p4.push_back(p4);
                dim_p5.push_back(p5);
                dim_s1.push_back(s1);
                dim_s2.push_back(s2);
                dim_kflags.push_back(kflag ? 1 : 0);
                dim_has_tm.push_back(has_tm ? 1 : 0);
                dim_tm.push_back({tm.x, tm.y, tm.z});
                dim_has_to.push_back(has_to ? 1 : 0);
                dim_to_strs.push_back(std::move(to_str));
                dim_trot.push_back(finite_or(dim->textRotation(), 0.0));
                dim_att.push_back(static_cast<std::uint8_t>(
                    std::clamp(static_cast<int>(dim->textAttachment()), 1, 9)));
                dim_has_am.push_back(has_am ? 1 : 0);
                dim_am.push_back(has_am ? meas : 0.0);
                dim_has_ab.push_back(has_ab ? 1 : 0);
                dim_ab.push_back(ab_id);
                dim_has_ext.push_back(he ? 1 : 0);
                dim_ext.push_back(ext);
                handled = true;
            }
        } else if (auto* vp = AcDbViewport::cast(ent.object())) {
            if (vp->number() != 1 || read_entity_id(vp).has_value()) {
                const AcGePoint3d center = vp->centerPoint();
                const AcGePoint2d vc = vp->viewCenter();
                const AcGePoint3d vt = vp->viewTarget();
                AcGeVector3d vd = vp->viewDirection();
                if (vd.length() <= 1e-12) {
                    vd = AcGeVector3d::kZAxis;
                }
                const double w = finite_pos(vp->width(), 1.0);
                const double h = finite_pos(vp->height(), 1.0);
                const double vh = finite_pos(vp->viewHeight(), h);
                const double lens = finite_pos(vp->lensLength(), 50.0);

                std::uint32_t flags = 0;
                if (vp->isOn()) flags |= CADF_VIEWPORT_FLAG_ON;
                if (vp->isLocked()) flags |= CADF_VIEWPORT_FLAG_LOCKED;
                if (vp->isPerspectiveOn()) flags |= CADF_VIEWPORT_FLAG_PERSPECTIVE;
                if (vp->isFrontClipOn()) flags |= CADF_VIEWPORT_FLAG_FRONT_CLIP;
                if (vp->isBackClipOn()) flags |= CADF_VIEWPORT_FLAG_BACK_CLIP;
                if (vp->isUcsFollowModeOn()) flags |= CADF_VIEWPORT_FLAG_UCS_FOLLOW;
                if (vp->isNonRectClipOn()) flags |= CADF_VIEWPORT_FLAG_NON_RECT_CLIP;

                std::uint8_t ckind = CADF_VIEWPORT_CLIP_NONE;
                std::uint64_t ceid = 0;
                const AcDbObjectId clip_oid = vp->nonRectClipEntityId();
                if (!clip_oid.isNull()) {
                    if (auto cit = space_eids.find(clip_oid); cit != space_eids.end()) {
                        ckind = CADF_VIEWPORT_CLIP_ENTITY_REF;
                        ceid = cit->second;
                    }
                }

                // Collect frozen layers and per-viewport layer property overrides.
                std::unordered_set<AcDbObjectId, ObjectIdHash> frozen_set;
                AcDbObjectIdArray frozen_ids;
                if (vp->getFrozenLayerList(frozen_ids) == Acad::eOk) {
                    for (int fi = 0; fi < frozen_ids.length(); ++fi) {
                        frozen_set.insert(frozen_ids[fi]);
                    }
                }
                std::vector<CadfViewportLayerOverride> this_los;
                for (const auto& [layer_oid, cadf_lid] : tables.layers) {
                    const bool is_frozen = frozen_set.count(layer_oid) > 0;
                    CadfViewportLayerOverride lo{};
                    lo.layer_id = cadf_lid;
                    lo.frozen = is_frozen;

                    bool any_ovr = is_frozen;
                    AcDbObjectPointer<AcDbLayerTableRecord> lrec(layer_oid, AcDb::kForRead);
                    if (lrec.openStatus() == Acad::eOk) {
                        bool is_ovr = false;
                        const AcCmColor c = lrec->color(oid, is_ovr);
                        if (is_ovr) {
                            lo.has_color = true;
                            lo.color = from_accm_color(c);
                            any_ovr = true;
                        }
                        is_ovr = false;
                        const AcDbObjectId ltoid = lrec->linetypeObjectId(oid, is_ovr);
                        if (is_ovr) {
                            if (auto ltit = tables.linetypes.find(ltoid);
                                ltit != tables.linetypes.end()) {
                                lo.has_linetype_id = true;
                                lo.linetype_id = ltit->second;
                                any_ovr = true;
                            }
                        }
                        is_ovr = false;
                        const AcDb::LineWeight lw = lrec->lineWeight(oid, is_ovr);
                        if (is_ovr) {
                            lo.has_lineweight = true;
                            lo.lineweight = static_cast<std::int16_t>(lw);
                            any_ovr = true;
                        }
                        is_ovr = false;
                        const AcCmTransparency tr = lrec->transparency(oid, is_ovr);
                        if (is_ovr && tr.isByAlpha()) {
                            lo.has_transparency = true;
                            lo.transparency = tr.alpha();
                            any_ovr = true;
                        }
                    }
                    if (any_ovr) {
                        this_los.push_back(lo);
                    }
                }
                std::sort(this_los.begin(),
                          this_los.end(),
                          [](const CadfViewportLayerOverride& a, const CadfViewportLayerOverride& b) {
                              return a.layer_id < b.layer_id;
                          });
                for (const auto& lo : this_los) {
                    vp_los.push_back(lo);
                }

                const std::int16_t vnum = vp->number() >= 2 ? vp->number() : 0;
                vp_cp.push_back(cp);
                vp_center.push_back({center.x, center.y, center.z});
                vp_w.push_back(w);
                vp_h.push_back(h);
                vp_vc.push_back({vc.x, vc.y});
                vp_vt.push_back({vt.x, vt.y, vt.z});
                vp_vd.push_back({vd.x, vd.y, vd.z});
                vp_vh.push_back(vh);
                vp_twist.push_back(finite_or(vp->twistAngle(), 0.0));
                vp_lens.push_back(lens);
                vp_fcz.push_back(finite_or(vp->frontClipDistance(), 0.0));
                vp_bcz.push_back(finite_or(vp->backClipDistance(), 0.0));
                vp_num.push_back(vnum);
                vp_flags.push_back(flags);
                vp_ckind.push_back(ckind);
                vp_ceid.push_back(ceid);
                vp_lo_off.push_back(static_cast<std::uint32_t>(vp_los.size()));
                handled = true;
            }
        } else if (auto* ray = AcDbRay::cast(ent.object())) {
            const AcGePoint3d o = ray->basePoint();
            const AcGeVector3d d = ray->unitDir();
            if (d.length() > 1e-12) {
                ray_cp.push_back(cp);
                ray_orig.push_back({o.x, o.y, o.z});
                ray_dir.push_back({d.x, d.y, d.z});
                handled = true;
            }
        } else if (auto* xln = AcDbXline::cast(ent.object())) {
            const AcGePoint3d o = xln->basePoint();
            const AcGeVector3d d = xln->unitDir();
            if (d.length() > 1e-12) {
                xln_cp.push_back(cp);
                xln_orig.push_back({o.x, o.y, o.z});
                xln_dir.push_back({d.x, d.y, d.z});
                handled = true;
            }
        } else if (auto* ldr = AcDbLeader::cast(ent.object())) {
            const int nv = ldr->numVertices();
            if (nv >= 2) {
                for (int vi = 0; vi < nv; ++vi) {
                    const AcGePoint3d p = ldr->vertexAt(vi);
                    ldr_verts.push_back({p.x, p.y, p.z});
                }
                const AcDbObjectId ds_oid = ldr->dimensionStyle();
                auto ds_it = tables.dim_styles.find(ds_oid);
                const std::uint32_t dsid =
                    (ds_it != tables.dim_styles.end()) ? ds_it->second : tables.default_dim_style_id;

                std::string ovr_pf;
                CadfDimStyleOverrides ovr{};
                AcDbDimStyleTableRecord* ovr_rec = new AcDbDimStyleTableRecord();
                if (ldr->getDimstyleData(ovr_rec) == Acad::eOk && ovr_rec != nullptr) {
                    ovr = extract_dim_style_overrides(ovr_rec, ds_oid, tables, ovr_pf);
                }
                delete ovr_rec;

                bool has_aref = false;
                std::uint64_t aref = 0;
                const AcDbObjectId aoid = ldr->annotationObjId();
                if (!aoid.isNull()) {
                    if (auto ait = space_eids.find(aoid); ait != space_eids.end()) {
                        has_aref = true;
                        aref = ait->second;
                    }
                }
                std::uint8_t atype = 3;
                switch (ldr->annoType()) {
                    case AcDbLeader::kMText: atype = 0; break;
                    case AcDbLeader::kFcf: atype = 1; break;
                    case AcDbLeader::kBlockRef: atype = 2; break;
                    case AcDbLeader::kNoAnno:
                    default: atype = 3; break;
                }
                std::array<double, 3> ext{};
                const bool he = normalize_extrusion(ldr->normal(), ext);

                ldr_cp.push_back(cp);
                ldr_voff.push_back(static_cast<std::uint32_t>(ldr_verts.size()));
                ldr_sids.push_back(dsid);
                ldr_ovrs.push_back(ovr);
                ldr_ovr_pf_strs.push_back(std::move(ovr_pf));
                ldr_has_aref.push_back(has_aref ? 1 : 0);
                ldr_aref.push_back(aref);
                ldr_atype.push_back(atype);
                ldr_arrow.push_back(ldr->hasArrowHead() ? 1 : 0);
                ldr_hook.push_back(ldr->hasHookLine() ? 1 : 0);
                ldr_hookx.push_back(1);
                ldr_spline.push_back(ldr->isSplined() ? 1 : 0);
                ldr_hdir.push_back({1.0, 0.0, 0.0});
                ldr_th.push_back(finite_nonneg(ldr->annoHeight(), 0.0));
                ldr_tw.push_back(finite_nonneg(ldr->annoWidth(), 0.0));
                ldr_has_ext.push_back(he ? 1 : 0);
                ldr_ext.push_back(ext);
                handled = true;
            }
        } else if (auto* ml = AcDbMLeader::cast(ent.object())) {
            const AcDbObjectId mls_oid = get_mleader_style_id(ml);
            auto mls_it = tables.mleader_styles.find(mls_oid);
            const std::uint32_t mlsid =
                (mls_it != tables.mleader_styles.end()) ? mls_it->second : tables.default_mleader_style_id;

            AcDbIntArray cluster_indices;
            if (ml->getLeaderIndexes(cluster_indices) == Acad::eOk) {
                for (int ci = 0; ci < cluster_indices.length(); ++ci) {
                    const int cidx = cluster_indices[ci];
                    AcGeVector3d ddir(1.0, 0.0, 0.0);
                    ml->getDoglegDirection(cidx, ddir);
                    double dlen = 0.0;
                    if (ml->doglegLength(cidx, dlen) != Acad::eOk) {
                        dlen = ml->doglegLength();
                    }
                    AcDbIntArray line_indices;
                    const std::uint32_t line_start = static_cast<std::uint32_t>(ml_lvoff.size() - 1);
                    AcGePoint3d landing_pt(0.0, 0.0, 0.0);
                    bool got_landing = false;
                    if (mleader_cluster_line_indexes(ml, cidx, line_indices) == Acad::eOk) {
                        for (int li = 0; li < line_indices.length(); ++li) {
                            const int lidx = line_indices[li];
                            int nv = 0;
                            if (ml->numVertices(lidx, nv) == Acad::eOk && nv >= 1) {
                                for (int vi = 0; vi < nv; ++vi) {
                                    AcGePoint3d pt;
                                    if (ml->getVertex(lidx, vi, pt) == Acad::eOk) {
                                        ml_lverts.push_back({pt.x, pt.y, pt.z});
                                        if (vi == nv - 1 && !got_landing) {
                                            landing_pt = pt;
                                            got_landing = true;
                                        }
                                    }
                                }
                                ml_lvoff.push_back(static_cast<std::uint32_t>(ml_lverts.size()));
                            }
                        }
                    }
                    const std::uint32_t line_count =
                        static_cast<std::uint32_t>((ml_lvoff.size() - 1) - line_start);
                    CadfMLeaderClusterInfo cinfo{};
                    cinfo.landing_point[0] = landing_pt.x;
                    cinfo.landing_point[1] = landing_pt.y;
                    cinfo.landing_point[2] = landing_pt.z;
                    cinfo.dogleg_vector[0] = ddir.x;
                    cinfo.dogleg_vector[1] = ddir.y;
                    cinfo.dogleg_vector[2] = ddir.z;
                    cinfo.dogleg_length = finite_nonneg(dlen, 0.0);
                    cinfo.line_offset = line_start;
                    cinfo.line_count = line_count;
                    ml_clusters.push_back(cinfo);
                }
            }

            CadfMLeaderContentInfo cinfo{};
            std::string mt_str;
            const AcDbMLeaderStyle::ContentType ctype = ml->contentType();
            if (ctype == AcDbMLeaderStyle::kMTextContent) {
                AcDbMText* mt_raw = ml->mtext();
                if (mt_raw != nullptr) {
                    cinfo.kind = CADF_MLEADER_CONTENT_MTEXT;
                    const AcGePoint3d loc = mt_raw->location();
                    const AcGeVector3d dir = mt_raw->direction();
                    cinfo.position[0] = loc.x;
                    cinfo.position[1] = loc.y;
                    cinfo.position[2] = loc.z;
                    cinfo.direction[0] = dir.x;
                    cinfo.direction[1] = dir.y;
                    cinfo.direction[2] = dir.z;
                    mt_str = take_achar_utf8(mt_raw->contents());
                    auto st_it = tables.text_styles.find(mt_raw->textStyle());
                    cinfo.text_style_id =
                        (st_it != tables.text_styles.end()) ? st_it->second : tables.default_style_id;
                    cinfo.text_height = finite_pos(mt_raw->textHeight(), 0.18);
                    cinfo.width = finite_nonneg(mt_raw->width(), 0.0);
                    cinfo.rotation = finite_or(mt_raw->rotation(), 0.0);
                    cinfo.attachment = static_cast<std::uint8_t>(
                        std::clamp(static_cast<int>(mt_raw->attachment()), 1, 9));
                    cinfo.color = from_accm_color(mt_raw->color());
                    delete mt_raw;
                } else {
                    cinfo.kind = CADF_MLEADER_CONTENT_NONE;
                }
            } else if (ctype == AcDbMLeaderStyle::kBlockContent) {
                auto bit = tables.blocks.find(ml->blockContentId());
                if (bit != tables.blocks.end()) {
                    cinfo.kind = CADF_MLEADER_CONTENT_BLOCK;
                    cinfo.block_id = bit->second;
                    AcGePoint3d bpos(0.0, 0.0, 0.0);
                    ml->getBlockPosition(bpos);
                    cinfo.position[0] = bpos.x;
                    cinfo.position[1] = bpos.y;
                    cinfo.position[2] = bpos.z;
                    const AcGeScale3d bsc = ml->blockScale();
                    cinfo.scale[0] = bsc.sx;
                    cinfo.scale[1] = bsc.sy;
                    cinfo.scale[2] = bsc.sz;
                    cinfo.rotation = finite_or(ml->blockRotation(), 0.0);
                    cinfo.color = from_accm_color(ml->blockColor());
                } else {
                    cinfo.kind = CADF_MLEADER_CONTENT_NONE;
                }
            } else {
                cinfo.kind = CADF_MLEADER_CONTENT_NONE;
            }

            std::uint8_t ltype = 1;
            switch (ml->leaderLineType()) {
                case AcDbMLeaderStyle::kInVisibleLeader: ltype = 0; break;
                case AcDbMLeaderStyle::kSplineLeader: ltype = 2; break;
                case AcDbMLeaderStyle::kStraightLeader:
                default: ltype = 1; break;
            }
            std::array<double, 3> ext{};
            const bool he = normalize_extrusion(ml->normal(), ext);

            ml_cp.push_back(cp);
            ml_sids.push_back(mlsid);
            ml_coff.push_back(static_cast<std::uint32_t>(ml_clusters.size()));
            ml_contents.push_back(cinfo);
            ml_content_strs.push_back(std::move(mt_str));
            ml_scales.push_back(finite_pos(ml->scale(), 1.0));
            ml_ltypes.push_back(ltype);
            ml_eland.push_back(ml->enableLanding() ? 1 : 0);
            ml_edog.push_back(ml->enableDogleg() ? 1 : 0);
            ml_has_ext.push_back(he ? 1 : 0);
            ml_ext.push_back(ext);
            handled = true;
        }

        if (handled) {
            if (need_draw_order_call) {
                space_draw_order.push_back(eid);
            }
            ++draw_idx;
            ++buffered_entities;
            if (buffered_entities >= kExportFlushChunkSize) {
                if (!flush_soa_batches()) {
                    return false;
                }
            }
        }
    }

    if (buffered_entities > 0) {
        if (!flush_soa_batches()) {
            return false;
        }
    }

    if (need_draw_order_call && !space_draw_order.empty()) {
        if (cadf_doc_set_space_draw_order(
                doc, job.space_id, space_draw_order.data(), space_draw_order.size()) != CADF_OK) {
            err = last_ffi_err("cadf_doc_set_space_draw_order");
            return false;
        }
    }

    return true;
}

bool inspect_sidecar_v02_tables(
    const std::vector<std::uint8_t>& bytes,
    bool& need_dim,
    bool& need_mleader,
    bool& need_table) {
    if (bytes.size() < 16 || std::memcmp(bytes.data(), "CSDC", 4) != 0) {
        return false;
    }
    std::size_t pos = 4;
    auto read_u16 = [&](std::uint16_t& out) -> bool {
        if (pos + 2 > bytes.size()) return false;
        out = static_cast<std::uint16_t>(bytes[pos]) |
              (static_cast<std::uint16_t>(bytes[pos + 1]) << 8);
        pos += 2;
        return true;
    };
    auto read_u32 = [&](std::uint32_t& out) -> bool {
        if (pos + 4 > bytes.size()) return false;
        out = static_cast<std::uint32_t>(bytes[pos]) |
              (static_cast<std::uint32_t>(bytes[pos + 1]) << 8) |
              (static_cast<std::uint32_t>(bytes[pos + 2]) << 16) |
              (static_cast<std::uint32_t>(bytes[pos + 3]) << 24);
        pos += 4;
        return true;
    };
    auto skip = [&](std::size_t n) -> bool {
        if (n > bytes.size() - pos) return false;
        pos += n;
        return true;
    };
    auto skip_str = [&]() -> bool {
        std::uint32_t len = 0;
        return read_u32(len) && skip(len);
    };
    auto skip_id_name_map = [&](std::uint32_t& out_count) -> bool {
        if (!read_u32(out_count)) return false;
        for (std::uint32_t i = 0; i < out_count; ++i) {
            if (!skip(4) || !skip_str()) return false;
        }
        return true;
    };

    std::uint16_t version = 0;
    if (!read_u16(version)) return false;
    if (!skip(10)) return false;  // reserved (2) + checksum (8)

    // v1 body: ext_bytes, blobs, metadata properties
    std::uint32_t ext_len = 0;
    if (!read_u32(ext_len) || !skip(ext_len)) return false;
    std::uint32_t blob_count = 0;
    if (!read_u32(blob_count)) return false;
    for (std::uint32_t i = 0; i < blob_count; ++i) {
        std::uint32_t blen = 0;
        if (!skip(8) || !read_u32(blen) || !skip(blen)) return false;
    }
    std::uint32_t prop_count = 0;
    if (!read_u32(prop_count)) return false;
    for (std::uint32_t i = 0; i < prop_count; ++i) {
        if (!skip_str() || !skip_str()) return false;
    }

    if (version < 3) {
        return true;
    }

    // v2 body: 4 id->name maps + spaces + block_aabbs + layout_extents
    std::uint32_t tmp_count = 0;
    for (int m = 0; m < 4; ++m) {
        if (!skip_id_name_map(tmp_count)) return false;
    }
    std::uint32_t space_count = 0;
    if (!read_u32(space_count)) return false;
    for (std::uint32_t i = 0; i < space_count; ++i) {
        if (!skip(5) || !skip_str()) return false;
    }
    std::uint32_t blk_aabb_count = 0;
    if (!read_u32(blk_aabb_count)) return false;
    for (std::uint32_t i = 0; i < blk_aabb_count; ++i) {
        if (!skip_str() || !skip(48)) return false;
    }
    std::uint32_t layout_ext_count = 0;
    if (!read_u32(layout_ext_count)) return false;
    for (std::uint32_t i = 0; i < layout_ext_count; ++i) {
        if (!skip(1) || !skip_str() || !skip(48)) return false;
    }

    // v3 body: dim_style_names, mleader_style_names, table_style_names
    std::uint32_t dim_count = 0;
    std::uint32_t mleader_count = 0;
    std::uint32_t table_count = 0;
    if (!skip_id_name_map(dim_count) ||
        !skip_id_name_map(mleader_count) ||
        !skip_id_name_map(table_count)) {
        return false;
    }
    if (dim_count > 0) need_dim = true;
    if (mleader_count > 0) need_mleader = true;
    if (table_count > 0) need_table = true;
    return true;
}

}  // namespace

bool cadf_export_from_db(AcDbDatabase* db, const char* path_utf8, std::string& err) {
    err.clear();
    if (db == nullptr) {
        err = "null AcDbDatabase";
        return false;
    }
    if (path_utf8 == nullptr || path_utf8[0] == '\0') {
        err = "empty output path";
        return false;
    }

    CadfDocGuard doc_guard;
    if (cadf_doc_new(&doc_guard.doc) != CADF_OK) {
        err = last_ffi_err("cadf_doc_new");
        return false;
    }

    // Export $INSUNITS via explicit FFI lookup table.
    std::uint16_t cadf_units = 0;
    const std::uint16_t insunits = static_cast<std::uint16_t>(db->insunits());
    if (cadf_insunits_to_units(insunits, &cadf_units) != CADF_OK) {
        cadf_units = 0;  // fallback to Unitless for unmapped host unit codes
    }
    if (cadf_doc_set_units(doc_guard.doc, cadf_units) != CADF_OK) {
        err = last_ffi_err("cadf_doc_set_units");
        return false;
    }

    ExportTables tables;
    if (!export_linetypes(db, doc_guard.doc, tables, err)) {
        return false;
    }
    if (!export_text_styles(db, doc_guard.doc, tables, err)) {
        return false;
    }
    if (!export_layers(db, doc_guard.doc, tables, err)) {
        return false;
    }

    std::vector<SpaceExportJob> jobs;
    if (!export_layouts_and_blocks(db, doc_guard.doc, tables, jobs, err)) {
        return false;
    }

    // Restore D2 Host-DB Sidecar first into buffer so we know whether extended style tables
    // are needed for CSDC v3 remapping or v0.2 entities (keeping pure v0.1 drawings at FormatVersion 0.1).
    std::vector<std::uint8_t> sidecar_bytes;
    std::string sidecar_err;
    const bool has_sidecar = read_sidecar_xrecord(db, sidecar_bytes, sidecar_err) && !sidecar_bytes.empty();

    bool need_dim_styles = false;
    bool need_mleader_styles = false;
    bool need_table_styles = false;
    if (has_sidecar &&
        !inspect_sidecar_v02_tables(
            sidecar_bytes, need_dim_styles, need_mleader_styles, need_table_styles)) {
        // Conservatively export all extended style tables if sidecar header could not be parsed.
        need_dim_styles = true;
        need_mleader_styles = true;
        need_table_styles = true;
    }
    if (!(need_dim_styles && need_mleader_styles && need_table_styles)) {
        for (const SpaceExportJob& job : jobs) {
            AcDbObjectPointer<AcDbBlockTableRecord> btr(job.btr_id, AcDb::kForRead);
            if (btr.openStatus() != Acad::eOk) continue;
            AcDbBlockTableRecordIterator* raw_it = nullptr;
            if (btr->newIterator(raw_it) != Acad::eOk || raw_it == nullptr) continue;
            for (; !raw_it->done(); raw_it->step()) {
                AcDbEntity* raw_ent = nullptr;
                if (raw_it->getEntity(raw_ent, AcDb::kForRead) != Acad::eOk || raw_ent == nullptr) {
                    continue;
                }
                if (AcDbDimension::cast(raw_ent) != nullptr || AcDbLeader::cast(raw_ent) != nullptr) {
                    need_dim_styles = true;
                } else if (AcDbMLeader::cast(raw_ent) != nullptr) {
                    need_mleader_styles = true;
                } else if (AcDbTable::cast(raw_ent) != nullptr) {
                    need_table_styles = true;
                }
                raw_ent->close();
                if (need_dim_styles && need_mleader_styles && need_table_styles) break;
            }
            delete raw_it;
            if (need_dim_styles && need_mleader_styles && need_table_styles) break;
        }
    }

    // Export v0.2 extended style tables AFTER blocks (arrow/content BlockIds exist)
    // and BEFORE sidecar import & space entities (CSDC v3 remapping & entity style resolution).
    if (need_dim_styles && !export_dim_styles(db, doc_guard.doc, tables, err)) {
        return false;
    }
    if (need_mleader_styles && !export_mleader_styles(db, doc_guard.doc, tables, err)) {
        return false;
    }
    if (need_table_styles && !export_table_styles(db, doc_guard.doc, tables, err)) {
        return false;
    }

    if (has_sidecar) {
        if (cadf_doc_import_sidecar_bytes(
                doc_guard.doc, sidecar_bytes.data(), sidecar_bytes.size()) != CADF_OK) {
            err = last_ffi_err("cadf_doc_import_sidecar_bytes");
            return false;
        }
    }

    for (const SpaceExportJob& job : jobs) {
        if (!export_space_entities(doc_guard.doc, job, tables, err)) {
            return false;
        }
    }

    if (cadf_doc_save_path(doc_guard.doc, path_utf8, nullptr) != CADF_OK) {
        err = last_ffi_err("cadf_doc_save_path");
        return false;
    }

    return true;
}

}  // namespace cadf_arx
