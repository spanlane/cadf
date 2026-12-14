// SPDX-License-Identifier: MIT OR Apache-2.0
// Cross-host parity shim for AutoCAD ObjectARX and BricsCAD BRX (macOS & Windows).

#pragma once

#include <string>

#include "host_headers.hpp"

namespace cadf_arx {

/// Returns the current DBMOD sysvar bitmask (0 if unmodified or unavailable).
int get_dbmod(AcDbDatabase* db);

/// Resets the DBMOD bitmask on `db` to 0 via `acdbSetDbmod(db, 0)`.
void reset_dbmod(AcDbDatabase* db);

/// Sets the MDI document tab/window title using a UTF-8 string.
void set_doc_title(AcApDocument* doc, const std::string& utf8_title);

/// Returns the current FILEDIA sysvar value (defaults to 1 if unavailable).
int get_filedia();

/// Returns the current EXPERT sysvar value (defaults to 0 if unavailable).
int get_expert();

/// Extracts the filename component after the last '/' or '\' in a UTF-8 path.
std::string path_basename_utf8(const std::string& path);

/// Converts an SDK-allocated `ACHAR*` string to UTF-8 and frees it with `acutDelString`.
std::string take_achar_utf8(ACHAR* raw);

/// Returns `AcDbMLeader::MLeaderStyle()` cleanly across ARX (const) and BRX (non-const).
AcDbObjectId get_mleader_style_id(const AcDbMLeader* ml);

/// Reads `AcDbTable` cell border properties via the `const` `AcDb::CellEdgeMask` overloads
/// (required on BRX where `GridLineType` overloads are non-const).
AcDb::Visibility table_cell_grid_visibility(const AcDbTable* tbl,
                                            int row,
                                            int col,
                                            AcDb::CellEdgeMask edge);
AcCmColor table_cell_grid_color(const AcDbTable* tbl,
                                int row,
                                int col,
                                AcDb::CellEdgeMask edge);
AcDb::LineWeight table_cell_grid_lineweight(const AcDbTable* tbl,
                                            int row,
                                            int col,
                                            AcDb::CellEdgeMask edge);

/// Viewport boolean state setters using ARX/BRX-portable pair methods.
void set_viewport_on(AcDbViewport* vp, bool on);
void set_viewport_locked(AcDbViewport* vp, bool locked);
void set_viewport_perspective(AcDbViewport* vp, bool on);
void set_viewport_front_clip(AcDbViewport* vp, bool on);
void set_viewport_back_clip(AcDbViewport* vp, bool on);
void set_viewport_ucs_follow(AcDbViewport* vp, bool on);
void set_viewport_non_rect_clip(AcDbViewport* vp, bool on);

/// `AcDbArcDimension::isPartial` / `setIsPartial` portable wrapper (absent in macOS libbrx24).
bool arc_dim_is_partial(const AcDbArcDimension* dim);
void arc_dim_set_is_partial(AcDbArcDimension* dim, bool partial);

/// `AcDbMLeaderStyle::leaderLineWeight` portable wrapper (absent in macOS libbrx24).
AcDb::LineWeight mleader_style_lineweight(const AcDbMLeaderStyle* style);
void mleader_style_set_lineweight(AcDbMLeaderStyle* style, AcDb::LineWeight lw);

/// `AcDbTableStyle::gridColor` / `setGridColor` portable wrapper:
/// BricsCAD V24 BRX's legacy `(AcCmColor, int, int)` overload raises a modal
/// "BRX FUNCTION NOT IMPLEMENTED YET" dialog; Windows BRX uses the cell-style
/// overload (absent from macOS libbrx24).
AcCmColor table_style_grid_color(const AcDbTableStyle* style);
void table_style_set_grid_color(AcDbTableStyle* style, const AcCmColor& color);

/// Returns leader line indexes belonging to `cluster_idx` using the 1-arg `getLeaderLineIndexes`
/// + `getLeaderIndex` pair portable across ARX 25/27 and BRX 24/25.
Acad::ErrorStatus mleader_cluster_line_indexes(const AcDbMLeader* ml,
                                               int cluster_idx,
                                               AcDbIntArray& out_lines);

}  // namespace cadf_arx
