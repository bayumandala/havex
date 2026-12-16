use havex_geom::Vec3;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fmt::Write as _;

/// Diagnostic severity level.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    Info,
    Warning,
    HardWarning,
}

/// Individual diagnostic issue discovered during import or sanitization.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DiagnosticIssue {
    pub severity: Severity,
    pub code: String,
    pub message: String,
    pub location: Option<Vec3>,
    pub layer: Option<String>,
}

/// Per-layer entity counts captured during import.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LayerStats {
    pub points: usize,
    pub polylines: usize,
    pub triangles: usize,
    #[serde(default)]
    pub texts: usize,
}

/// Count of unsupported DXF entities encountered without crashing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnsupportedEntityCount {
    pub entity_type: String,
    pub layer: String,
    pub count: usize,
}

/// Point quarantined due to NaN/Inf, Z outlier, or hard warning flag.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct QuarantinedPoint {
    /// Finite world coordinate, or `None` if the input contained `NaN`/`Inf`.
    pub point: Option<Vec3>,
    pub layer: String,
    pub reason: String,
}

/// Deterministic diagnostic report produced by import and sanitization.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct DiagnosticReport {
    pub source_format: String,
    pub layers: BTreeMap<String, LayerStats>,
    pub total_points_in: usize,
    pub total_polylines_in: usize,
    pub total_triangles_in: usize,
    #[serde(default)]
    pub total_texts_in: usize,
    pub unsupported_entities: Vec<UnsupportedEntityCount>,
    pub non_default_extrusion_count: usize,
    pub malformed_rows: usize,
    pub quarantined_points: Vec<QuarantinedPoint>,
    pub snapped_duplicates: usize,
    pub z_conflict_count: usize,
    pub zero_length_segments_removed: usize,
    pub duplicate_segments_removed: usize,
    pub breakline_splits: usize,
    pub breakline_hard_warnings: usize,
    pub degenerate_triangles_removed: usize,
    pub non_manifold_edges: usize,
    pub issues: Vec<DiagnosticIssue>,
}

impl DiagnosticReport {
    pub fn new(source_format: impl Into<String>) -> Self {
        Self {
            source_format: source_format.into(),
            ..Self::default()
        }
    }

    pub fn push_issue(
        &mut self,
        severity: Severity,
        code: impl Into<String>,
        message: impl Into<String>,
        location: Option<Vec3>,
        layer: Option<String>,
    ) {
        self.issues.push(DiagnosticIssue {
            severity,
            code: code.into(),
            message: message.into(),
            location,
            layer,
        });
    }

    pub fn hard_warning_count(&self) -> usize {
        self.issues
            .iter()
            .filter(|i| i.severity == Severity::HardWarning)
            .count()
    }

    pub fn warning_count(&self) -> usize {
        self.issues
            .iter()
            .filter(|i| i.severity == Severity::Warning)
            .count()
    }

    /// Format a concise human-readable report for CLI output.
    pub fn summary_text(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(
            out,
            "=== Havex Diagnostic Report ({}) ===",
            self.source_format
        );
        let _ = writeln!(
            out,
            "Input: {} points, {} polylines, {} triangles across {} layer(s)",
            self.total_points_in,
            self.total_polylines_in,
            self.total_triangles_in,
            self.layers.len()
        );
        if !self.layers.is_empty() {
            for (name, stats) in &self.layers {
                let _ = writeln!(
                    out,
                    "  - Layer '{}': {} pts, {} polylines, {} tris",
                    name, stats.points, stats.polylines, stats.triangles
                );
            }
        }
        if !self.unsupported_entities.is_empty() {
            let _ = writeln!(out, "Unsupported entities (gracefully skipped):");
            for u in &self.unsupported_entities {
                let _ = writeln!(
                    out,
                    "  - {} on layer '{}': {}",
                    u.entity_type, u.layer, u.count
                );
            }
        }
        let _ = writeln!(
            out,
            "Sanitization: {} quarantined, {} snapped duplicates ({} Z conflicts), {} zero-len segs removed, {} dup segs removed, {} breakline splits ({} HARD WARNINGS)",
            self.quarantined_points.len(),
            self.snapped_duplicates,
            self.z_conflict_count,
            self.zero_length_segments_removed,
            self.duplicate_segments_removed,
            self.breakline_splits,
            self.breakline_hard_warnings
        );
        if self.degenerate_triangles_removed > 0 || self.non_manifold_edges > 0 {
            let _ = writeln!(
                out,
                "3DFACE Validation: {} degenerate triangles removed, {} non-manifold edges",
                self.degenerate_triangles_removed, self.non_manifold_edges
            );
        }
        let _ = writeln!(
            out,
            "Issues: {} warnings, {} hard warnings",
            self.warning_count(),
            self.hard_warning_count()
        );
        out
    }
}
