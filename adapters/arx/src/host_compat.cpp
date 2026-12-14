// SPDX-License-Identifier: MIT OR Apache-2.0
// Cross-host parity shim for AutoCAD ObjectARX and BricsCAD BRX (macOS & Windows).

#include "host_compat.hpp"

#include <cstdio>

#include "utf8_conv.hpp"

extern int acdbSetDbmod(AcDbDatabase* pDb, int newVal);

namespace cadf_arx {

namespace {

int get_int_sysvar(const ACHAR* name, int default_value) {
    resbuf rb{};
    if (acedGetVar(name, &rb) != RTNORM) {
        return default_value;
    }
    if (rb.restype == RTSHORT) {
        return static_cast<int>(rb.resval.rint);
    }
    if (rb.restype == RTLONG) {
        return static_cast<int>(rb.resval.rlong);
    }
    return default_value;
}

}  // namespace

int get_dbmod(AcDbDatabase* db) {
    if (db == nullptr) {
        return 0;
    }
    return get_int_sysvar(ACRX_T("DBMOD"), 0);
}

void reset_dbmod(AcDbDatabase* db) {
    if (db == nullptr) {
        return;
    }
    acdbSetDbmod(db, 0);
}

void set_doc_title(AcApDocument* doc, const std::string& utf8_title) {
    if (doc == nullptr || utf8_title.empty()) {
        return;
    }
    const auto w = utf8_to_achar(utf8_title);
    doc->setDocTitle(w.c_str());
}

int get_filedia() {
    return get_int_sysvar(ACRX_T("FILEDIA"), 1);
}

int get_expert() {
    return get_int_sysvar(ACRX_T("EXPERT"), 0);
}

std::string path_basename_utf8(const std::string& path) {
    const std::size_t pos = path.find_last_of("/\\");
    if (pos == std::string::npos) {
        return path;
    }
    if (pos + 1 >= path.size()) {
        return path;
    }
    return path.substr(pos + 1);
}

std::string take_achar_utf8(ACHAR* raw) {
    if (raw == nullptr) {
        return {};
    }
    std::string out = achar_to_utf8(raw);
    acutDelString(raw);
    return out;
}

AcDbObjectId get_mleader_style_id(const AcDbMLeader* ml) {
    if (ml == nullptr) {
        return AcDbObjectId::kNull;
    }
    return const_cast<AcDbMLeader*>(ml)->MLeaderStyle();
}

AcDb::Visibility table_cell_grid_visibility(const AcDbTable* tbl,
                                            int row,
                                            int col,
                                            AcDb::CellEdgeMask edge) {
    return tbl->gridVisibility(row, col, edge);
}

AcCmColor table_cell_grid_color(const AcDbTable* tbl,
                                int row,
                                int col,
                                AcDb::CellEdgeMask edge) {
    return tbl->gridColor(row, col, edge);
}

AcDb::LineWeight table_cell_grid_lineweight(const AcDbTable* tbl,
                                            int row,
                                            int col,
                                            AcDb::CellEdgeMask edge) {
    return tbl->gridLineWeight(row, col, edge);
}

void set_viewport_on(AcDbViewport* vp, bool on) {
    if (vp == nullptr) return;
    if (on) {
        vp->setOn();
    } else {
        vp->setOff();
    }
}

void set_viewport_locked(AcDbViewport* vp, bool locked) {
    if (vp == nullptr) return;
    if (locked) {
        vp->setLocked();
    } else {
        vp->setUnlocked();
    }
}

void set_viewport_perspective(AcDbViewport* vp, bool on) {
    if (vp == nullptr) return;
    if (on) {
        vp->setPerspectiveOn();
    } else {
        vp->setPerspectiveOff();
    }
}

void set_viewport_front_clip(AcDbViewport* vp, bool on) {
    if (vp == nullptr) return;
    if (on) {
        vp->setFrontClipOn();
    } else {
        vp->setFrontClipOff();
    }
}

void set_viewport_back_clip(AcDbViewport* vp, bool on) {
    if (vp == nullptr) return;
    if (on) {
        vp->setBackClipOn();
    } else {
        vp->setBackClipOff();
    }
}

void set_viewport_ucs_follow(AcDbViewport* vp, bool on) {
    if (vp == nullptr) return;
    if (on) {
        vp->setUcsFollowModeOn();
    } else {
        vp->setUcsFollowModeOff();
    }
}

void set_viewport_non_rect_clip(AcDbViewport* vp, bool on) {
    if (vp == nullptr) return;
    if (on) {
        vp->setNonRectClipOn();
    } else {
        vp->setNonRectClipOff();
    }
}

bool arc_dim_is_partial(const AcDbArcDimension* dim) {
    if (dim == nullptr) return false;
#if defined(CAD_TARGET_BRX)
    (void)dim;
    return false;
#else
    return dim->isPartial();
#endif
}

void arc_dim_set_is_partial(AcDbArcDimension* dim, bool partial) {
    if (dim == nullptr) return;
#if defined(CAD_TARGET_BRX)
    (void)dim;
    (void)partial;
#else
    dim->setIsPartial(partial);
#endif
}

AcDb::LineWeight mleader_style_lineweight(const AcDbMLeaderStyle* style) {
    if (style == nullptr) return AcDb::kLnWtByLayer;
#if defined(CAD_TARGET_BRX)
    (void)style;
    return AcDb::kLnWtByLayer;
#else
    return style->leaderLineWeight();
#endif
}

void mleader_style_set_lineweight(AcDbMLeaderStyle* style, AcDb::LineWeight lw) {
    if (style == nullptr) return;
#if defined(CAD_TARGET_BRX)
    (void)style;
    (void)lw;
#else
    style->setLeaderLineWeight(lw);
#endif
}

AcCmColor table_style_grid_color(const AcDbTableStyle* style) {
    if (style == nullptr) {
        return AcCmColor();
    }
#if defined(CAD_TARGET_BRX)
    const auto app_w = utf8_to_achar("CADF");
    resbuf* rb = style->xData(app_w.c_str());
    if (rb != nullptr) {
        AcCmColor parsed;
        bool found = false;
        for (resbuf* cur = rb; cur != nullptr; cur = cur->rbnext) {
            if (cur->restype == AcDb::kDxfXdAsciiString && cur->resval.rstring != nullptr) {
                const std::string s = achar_to_utf8(cur->resval.rstring);
                if (s.rfind("CADF_TSGC:", 0) == 0) {
                    unsigned int tag = 0, r = 0, g = 0, b = 0;
                    if (std::sscanf(s.c_str() + 10, "%u:%u:%u:%u", &tag, &r, &g, &b) == 4) {
                        if (tag == 0) {
                            parsed.setColorIndex(256);  // ByLayer
                        } else if (tag == 1) {
                            parsed.setColorIndex(0);  // ByBlock
                        } else if (tag == 2) {
                            parsed.setColorIndex(static_cast<Adesk::UInt16>(r & 0xFF));
                        } else if (tag == 3) {
                            parsed.setRGB(static_cast<Adesk::UInt8>(r & 0xFF),
                                          static_cast<Adesk::UInt8>(g & 0xFF),
                                          static_cast<Adesk::UInt8>(b & 0xFF));
                        }
                        found = true;
                        break;
                    }
                }
            }
        }
        acutRelRb(rb);
        if (found) {
            return parsed;
        }
    }
    return AcCmColor();
#else
    return style->gridColor(AcDb::kHorzTop, AcDb::kDataRow);
#endif
}

void table_style_set_grid_color(AcDbTableStyle* style, const AcCmColor& color) {
    if (style == nullptr) return;
#if defined(CAD_TARGET_BRX)
    // BricsCAD V24 BRX's AcDbTableStyle::setGridColor(AcCmColor, int, int) is an unimplemented
    // stub that raises a modal "BRX FUNCTION NOT IMPLEMENTED YET" dialog, and the cell-style
    // overload is absent from brx24.lib/libbrx24.dylib. Persist grid_color via CADF XDATA.
    unsigned int tag = 0, r = 0, g = 0, b = 0;
    if (color.isByLayer()) {
        tag = 0;
    } else if (color.isByBlock()) {
        tag = 1;
    } else if (color.isByColor()) {
        tag = 3;
        r = color.red();
        g = color.green();
        b = color.blue();
    } else {
        tag = 2;
        r = static_cast<unsigned int>(color.colorIndex() & 0xFF);
    }
    char buf[64];
    std::snprintf(buf, sizeof(buf), "CADF_TSGC:%u:%u:%u:%u", tag, r, g, b);
    const auto app_w = utf8_to_achar("CADF");
    const auto val_w = utf8_to_achar(buf);
    resbuf* rb = acutBuildList(
        AcDb::kDxfRegAppName, app_w.c_str(),
        AcDb::kDxfXdAsciiString, val_w.c_str(),
        RTNONE);
    if (rb != nullptr) {
        style->setXData(rb);
        acutRelRb(rb);
    }
#else
    style->setGridColor(color, AcDb::kAllGridLines, AcDb::kAllRows);
#endif
}

Acad::ErrorStatus mleader_cluster_line_indexes(const AcDbMLeader* ml,
                                               int cluster_idx,
                                               AcDbIntArray& out_lines) {
    out_lines.setLogicalLength(0);
    if (ml == nullptr) return Acad::eNullEntityPointer;
    AcDbIntArray all_lines;
    const Acad::ErrorStatus es = ml->getLeaderLineIndexes(all_lines);
    if (es != Acad::eOk) {
        return es;
    }
    for (int i = 0; i < all_lines.length(); ++i) {
        int owner = -1;
        if (ml->getLeaderIndex(all_lines[i], owner) == Acad::eOk && owner == cluster_idx) {
            out_lines.append(all_lines[i]);
        }
    }
    return Acad::eOk;
}

}  // namespace cadf_arx
