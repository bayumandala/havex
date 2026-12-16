//! Background worker infrastructure with progress reporting and cooperative `AtomicBool`
//! cancellation (`DEC-002`, `DEC-003`).
//!
//! All heavy computations (DXF/CSV import >10 MB, sanitization, CDT, exact TIN-to-TIN volume,
//! Multi-Seam SR, Overdig/Underdig, and cross-section slicing) run off the UI thread so the
//! 3D viewport stays responsive at 60 FPS and jobs can be cancelled cleanly without panic or deadlock.

use havex_domain::SanitizeConfig;
use havex_geom::{
    build_cdt, compute_multi_seam_sr, compute_overdig_underdig, compute_tin_volume,
    slice_multi_seam_section, slice_surface_with_bvh, BoundaryFeature, BoundaryPolygon, FlatBvh,
    MultiSeamGeomResult, MultiSeamSectionResult, OverdigGeomResult, SeamInput, SeamSectionSpec,
    SectionPolyline, SurfaceSectionProfile, TinMesh, TinVolumeResult,
};
use havex_io::{
    extract_boundary_features_with_mode, read_ascii_file, read_dxf_file, sanitize_raw_data,
    AsciiFormatConfig, BoundaryHoleMode, DxfReadOptions, IoError, RawImportData,
};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::time::Instant;

/// Progress update emitted from a background worker to the UI thread.
#[derive(Debug, Clone)]
pub struct JobProgress {
    pub job_id: u64,
    /// Progress fraction clamped to `[0.0, 1.0]`.
    pub fraction: f32,
    pub stage: String,
    pub message: String,
}

/// Owned seam input cloned onto a background worker thread for Multi-Seam SR calculation.
#[derive(Debug, Clone)]
pub struct OwnedSeamSrInput {
    pub name: String,
    pub roof: TinMesh,
    pub floor: TinMesh,
    pub sg: f64,
    pub recovery: f64,
    pub cot: f64,
}

/// Owned seam input cloned onto a background worker thread for cross-section slicing.
#[derive(Debug, Clone)]
pub struct OwnedSeamSectionInput {
    pub name: String,
    pub roof: TinMesh,
    pub roof_bvh: FlatBvh,
    pub floor: TinMesh,
    pub floor_bvh: FlatBvh,
}

/// Owned extra surface input for simultaneous cross-section slicing.
#[derive(Debug, Clone)]
pub struct OwnedSurfaceSectionInput {
    pub id: String,
    pub name: String,
    pub color: [f32; 4],
    pub mesh: TinMesh,
    pub bvh: FlatBvh,
}

/// Request payload dispatched to [`WorkerManager`].
pub enum JobRequest {
    ImportSurface {
        path: PathBuf,
    },
    ImportBoundary {
        path: PathBuf,
    },
    ComputeCutFill {
        top_name: String,
        top: TinMesh,
        bottom_name: String,
        bottom: TinMesh,
        boundaries: Option<Vec<BoundaryPolygon>>,
    },
    ComputeMultiSeamSr {
        topo_name: String,
        topo: TinMesh,
        pit_base_name: String,
        pit_base: TinMesh,
        seams: Vec<OwnedSeamSrInput>,
        boundaries: Option<Vec<BoundaryPolygon>>,
    },
    ComputeOverdig {
        actual_name: String,
        actual: TinMesh,
        design_name: String,
        design: TinMesh,
        tolerance_m: f64,
        boundaries: Option<Vec<BoundaryPolygon>>,
    },
    SliceCrossSection {
        line: SectionPolyline,
        topo: Option<(String, TinMesh, FlatBvh)>,
        pit_base: Option<(String, TinMesh, FlatBvh)>,
        seams: Vec<OwnedSeamSectionInput>,
        extra_surfaces: Vec<OwnedSurfaceSectionInput>,
    },
}

/// Successful payload returned by a background job.
pub enum JobResult {
    SurfaceImported {
        name: String,
        source_path: PathBuf,
        tin: TinMesh,
        warnings: usize,
        hard_warnings: usize,
        elapsed_ms: f64,
    },
    BoundaryImported {
        name: String,
        source_path: PathBuf,
        features: Vec<BoundaryFeature>,
        elapsed_ms: f64,
    },
    CutFillComputed {
        top_name: String,
        bottom_name: String,
        result: TinVolumeResult,
        elapsed_ms: f64,
    },
    MultiSeamSrComputed {
        topo_name: String,
        pit_base_name: String,
        result: MultiSeamGeomResult,
        elapsed_ms: f64,
    },
    OverdigComputed {
        actual_name: String,
        design_name: String,
        result: OverdigGeomResult,
        elapsed_ms: f64,
    },
    CrossSectionSliced {
        result: MultiSeamSectionResult,
        extra_profiles: Vec<(String, [f32; 4], SurfaceSectionProfile)>,
        elapsed_ms: f64,
    },
}

/// Terminal outcome emitted when a background job finishes, cancels, or errors.
pub enum JobOutcome {
    Completed { job_id: u64, result: Box<JobResult> },
    Cancelled { job_id: u64, stage: String },
    Failed { job_id: u64, error: String },
}

/// Live UI status for the currently running background job.
#[derive(Debug, Clone)]
pub struct ActiveJobStatus {
    pub job_id: u64,
    pub label: String,
    pub fraction: f32,
    pub stage: String,
    pub message: String,
    pub cancel_requested: bool,
}

/// Handle to a running background job with cooperative cancellation.
struct RunningJob {
    job_id: u64,
    cancel_token: Arc<AtomicBool>,
    progress_rx: mpsc::Receiver<JobProgress>,
    outcome_rx: mpsc::Receiver<JobOutcome>,
}

/// Manages background jobs executed on the `rayon` thread pool with non-blocking polling
/// and cooperative `AtomicBool` cancellation.
pub struct WorkerManager {
    next_job_id: u64,
    running: Option<RunningJob>,
}

impl Default for WorkerManager {
    fn default() -> Self {
        Self::new()
    }
}

impl WorkerManager {
    pub fn new() -> Self {
        Self {
            next_job_id: 1,
            running: None,
        }
    }

    /// Returns `true` if a background job is currently running.
    #[inline]
    pub fn is_busy(&self) -> bool {
        self.running.is_some()
    }

    /// Request cooperative cancellation of the currently active job, if any.
    /// Returns the cancelled job ID if a job was active.
    pub fn cancel_active(&self) -> Option<u64> {
        if let Some(ref job) = self.running {
            job.cancel_token.store(true, Ordering::SeqCst);
            Some(job.job_id)
        } else {
            None
        }
    }

    /// Dispatch a [`JobRequest`] onto the `rayon` global thread pool.
    ///
    /// If another job is already running, its cancel token is signaled first before replacing
    /// the active handle so the UI never deadlocks waiting for a stale job.
    pub fn submit(&mut self, label: impl Into<String>, request: JobRequest) -> ActiveJobStatus {
        if let Some(prev) = self.running.take() {
            prev.cancel_token.store(true, Ordering::SeqCst);
        }

        let job_id = self.next_job_id;
        self.next_job_id = self.next_job_id.wrapping_add(1).max(1);

        let cancel_token = Arc::new(AtomicBool::new(false));
        let (progress_tx, progress_rx) = mpsc::channel();
        let (outcome_tx, outcome_rx) = mpsc::channel();

        let token_clone = Arc::clone(&cancel_token);
        let label_str = label.into();

        rayon::spawn(move || {
            let outcome = execute_job(job_id, request, &token_clone, &progress_tx);
            let _ = outcome_tx.send(outcome);
        });

        self.running = Some(RunningJob {
            job_id,
            cancel_token,
            progress_rx,
            outcome_rx,
        });

        ActiveJobStatus {
            job_id,
            label: label_str,
            fraction: 0.0,
            stage: "Queued".to_string(),
            message: "Starting background worker...".to_string(),
            cancel_requested: false,
        }
    }

    /// Spawn a custom cancellable closure on the `rayon` thread pool (useful for deterministic
    /// cancellation and progress testing).
    pub fn submit_custom<F>(&mut self, label: impl Into<String>, task: F) -> ActiveJobStatus
    where
        F: FnOnce(u64, Arc<AtomicBool>, mpsc::Sender<JobProgress>) -> JobOutcome + Send + 'static,
    {
        if let Some(prev) = self.running.take() {
            prev.cancel_token.store(true, Ordering::SeqCst);
        }

        let job_id = self.next_job_id;
        self.next_job_id = self.next_job_id.wrapping_add(1).max(1);

        let cancel_token = Arc::new(AtomicBool::new(false));
        let (progress_tx, progress_rx) = mpsc::channel();
        let (outcome_tx, outcome_rx) = mpsc::channel();

        let token_clone = Arc::clone(&cancel_token);
        let label_str = label.into();

        rayon::spawn(move || {
            let outcome = task(job_id, token_clone, progress_tx);
            let _ = outcome_tx.send(outcome);
        });

        self.running = Some(RunningJob {
            job_id,
            cancel_token,
            progress_rx,
            outcome_rx,
        });

        ActiveJobStatus {
            job_id,
            label: label_str,
            fraction: 0.0,
            stage: "Queued".to_string(),
            message: "Starting background worker...".to_string(),
            cancel_requested: false,
        }
    }

    /// Non-blocking poll for progress updates and terminal job outcome.
    pub fn poll(&mut self) -> (Vec<JobProgress>, Option<JobOutcome>) {
        let Some(ref job) = self.running else {
            return (Vec::new(), None);
        };

        let mut updates = Vec::new();
        while let Ok(p) = job.progress_rx.try_recv() {
            updates.push(p);
        }

        let outcome = match job.outcome_rx.try_recv() {
            Ok(out) => Some(out),
            Err(mpsc::TryRecvError::Empty) => None,
            Err(mpsc::TryRecvError::Disconnected) => Some(JobOutcome::Failed {
                job_id: job.job_id,
                error: "background worker channel disconnected unexpectedly".to_string(),
            }),
        };

        if outcome.is_some() {
            self.running = None;
        }

        (updates, outcome)
    }
}

#[inline]
fn is_cancelled(token: &AtomicBool) -> bool {
    token.load(Ordering::Relaxed)
}

#[inline]
fn send_progress(
    tx: &mpsc::Sender<JobProgress>,
    job_id: u64,
    fraction: f32,
    stage: &str,
    message: impl Into<String>,
) {
    let _ = tx.send(JobProgress {
        job_id,
        fraction: fraction.clamp(0.0, 1.0),
        stage: stage.to_string(),
        message: message.into(),
    });
}

fn execute_job(
    job_id: u64,
    request: JobRequest,
    cancel: &AtomicBool,
    progress_tx: &mpsc::Sender<JobProgress>,
) -> JobOutcome {
    let start = Instant::now();
    match request {
        JobRequest::ImportSurface { path } => {
            if is_cancelled(cancel) {
                return JobOutcome::Cancelled {
                    job_id,
                    stage: "Read file".to_string(),
                };
            }
            send_progress(
                progress_tx,
                job_id,
                0.15,
                "Reading file",
                format!("Streaming {}", path.display()),
            );
            let (raw, mut report) = match load_raw_file(&path) {
                Ok(v) => v,
                Err(e) => {
                    return JobOutcome::Failed {
                        job_id,
                        error: e.to_string(),
                    };
                }
            };

            if is_cancelled(cancel) {
                return JobOutcome::Cancelled {
                    job_id,
                    stage: "Sanitize".to_string(),
                };
            }
            send_progress(
                progress_tx,
                job_id,
                0.45,
                "Sanitizing",
                "Snapping vertices & resolving breaklines...",
            );
            let sanitize_cfg = SanitizeConfig::default();
            let sanitized = match sanitize_raw_data(&raw, &sanitize_cfg, &mut report) {
                Ok(v) => v,
                Err(e) => {
                    return JobOutcome::Failed {
                        job_id,
                        error: e.to_string(),
                    };
                }
            };

            if is_cancelled(cancel) {
                return JobOutcome::Cancelled {
                    job_id,
                    stage: "Build TIN".to_string(),
                };
            }
            send_progress(
                progress_tx,
                job_id,
                0.75,
                "Triangulating TIN",
                "Building 2.5D CDT / validating mesh...",
            );
            let tin = if !sanitized.mesh.triangles.is_empty() {
                match TinMesh::from_raw_mesh(
                    &sanitized.mesh,
                    sanitize_cfg.snap_tolerance,
                    sanitize_cfg.min_triangle_area,
                ) {
                    Ok(t) => t,
                    Err(e) => {
                        return JobOutcome::Failed {
                            job_id,
                            error: e.to_string(),
                        };
                    }
                }
            } else if sanitized.vertices.len() >= 3 {
                match build_cdt(
                    &sanitized.vertices,
                    &sanitized.breaklines,
                    sanitize_cfg.min_triangle_area,
                ) {
                    Ok(t) => t,
                    Err(e) => {
                        return JobOutcome::Failed {
                            job_id,
                            error: e.to_string(),
                        };
                    }
                }
            } else {
                return JobOutcome::Failed {
                    job_id,
                    error: format!("no triangulatable geometry found in '{}'", path.display()),
                };
            };

            if is_cancelled(cancel) {
                return JobOutcome::Cancelled {
                    job_id,
                    stage: "Finalize".to_string(),
                };
            }

            let name = path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("Surface")
                .to_string();

            let warnings = report
                .issues
                .iter()
                .filter(|i| matches!(i.severity, havex_io::Severity::Warning))
                .count();
            let hard_warnings = report
                .issues
                .iter()
                .filter(|i| matches!(i.severity, havex_io::Severity::HardWarning))
                .count();

            send_progress(progress_tx, job_id, 1.0, "Complete", "Surface ready.");
            JobOutcome::Completed {
                job_id,
                result: Box::new(JobResult::SurfaceImported {
                    name,
                    source_path: path,
                    tin,
                    warnings,
                    hard_warnings,
                    elapsed_ms: start.elapsed().as_secs_f64() * 1000.0,
                }),
            }
        }

        JobRequest::ImportBoundary { path } => {
            if is_cancelled(cancel) {
                return JobOutcome::Cancelled {
                    job_id,
                    stage: "Read boundary".to_string(),
                };
            }
            send_progress(
                progress_tx,
                job_id,
                0.25,
                "Reading boundary",
                format!("Streaming {}", path.display()),
            );
            let (raw, _report) = match load_raw_file(&path) {
                Ok(v) => v,
                Err(e) => {
                    return JobOutcome::Failed {
                        job_id,
                        error: e.to_string(),
                    };
                }
            };

            if is_cancelled(cancel) {
                return JobOutcome::Cancelled {
                    job_id,
                    stage: "Extract polygons".to_string(),
                };
            }
            send_progress(
                progress_tx,
                job_id,
                0.70,
                "Extracting polygons",
                "Detecting closed boundary loops...",
            );
            let features = match extract_boundary_features_with_mode(
                &raw,
                None,
                0.001,
                BoundaryHoleMode::Independent,
            ) {
                Ok(f) => f,
                Err(e) => {
                    return JobOutcome::Failed {
                        job_id,
                        error: e.to_string(),
                    };
                }
            };
            if features.is_empty() {
                return JobOutcome::Failed {
                    job_id,
                    error: format!("no closed boundary polygons found in '{}'", path.display()),
                };
            }
            if is_cancelled(cancel) {
                return JobOutcome::Cancelled {
                    job_id,
                    stage: "Finalize".to_string(),
                };
            }

            let name = path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("Boundary")
                .to_string();

            send_progress(progress_tx, job_id, 1.0, "Complete", "Boundary ready.");
            JobOutcome::Completed {
                job_id,
                result: Box::new(JobResult::BoundaryImported {
                    name,
                    source_path: path,
                    features,
                    elapsed_ms: start.elapsed().as_secs_f64() * 1000.0,
                }),
            }
        }

        JobRequest::ComputeCutFill {
            top_name,
            top,
            bottom_name,
            bottom,
            boundaries,
        } => {
            if is_cancelled(cancel) {
                return JobOutcome::Cancelled {
                    job_id,
                    stage: "Cut/Fill".to_string(),
                };
            }
            send_progress(
                progress_tx,
                job_id,
                0.20,
                "Cut/Fill Volume",
                format!("Computing exact TIN-to-TIN ({top_name} vs {bottom_name})..."),
            );
            let result = match compute_tin_volume(&top, &bottom, boundaries.as_deref()) {
                Ok(r) => r,
                Err(e) => {
                    return JobOutcome::Failed {
                        job_id,
                        error: e.to_string(),
                    };
                }
            };
            if is_cancelled(cancel) {
                return JobOutcome::Cancelled {
                    job_id,
                    stage: "Cut/Fill".to_string(),
                };
            }
            send_progress(progress_tx, job_id, 1.0, "Complete", "Cut/Fill finished.");
            JobOutcome::Completed {
                job_id,
                result: Box::new(JobResult::CutFillComputed {
                    top_name,
                    bottom_name,
                    result,
                    elapsed_ms: start.elapsed().as_secs_f64() * 1000.0,
                }),
            }
        }

        JobRequest::ComputeMultiSeamSr {
            topo_name,
            topo,
            pit_base_name,
            pit_base,
            seams,
            boundaries,
        } => {
            if is_cancelled(cancel) {
                return JobOutcome::Cancelled {
                    job_id,
                    stage: "Multi-Seam SR".to_string(),
                };
            }
            send_progress(
                progress_tx,
                job_id,
                0.20,
                "Multi-Seam SR",
                format!(
                    "Evaluating {} seam(s) between {topo_name} and {pit_base_name}...",
                    seams.len()
                ),
            );
            let seam_inputs: Vec<SeamInput<'_>> = seams
                .iter()
                .map(|s| SeamInput {
                    name: s.name.as_str(),
                    roof: &s.roof,
                    floor: &s.floor,
                    sg: s.sg,
                    recovery: s.recovery,
                    cot: s.cot,
                })
                .collect();

            let result = match compute_multi_seam_sr(
                &topo,
                &pit_base,
                &seam_inputs,
                boundaries.as_deref(),
            ) {
                Ok(r) => r,
                Err(e) => {
                    return JobOutcome::Failed {
                        job_id,
                        error: e.to_string(),
                    };
                }
            };
            if is_cancelled(cancel) {
                return JobOutcome::Cancelled {
                    job_id,
                    stage: "Multi-Seam SR".to_string(),
                };
            }
            send_progress(
                progress_tx,
                job_id,
                1.0,
                "Complete",
                "Multi-Seam SR finished.",
            );
            JobOutcome::Completed {
                job_id,
                result: Box::new(JobResult::MultiSeamSrComputed {
                    topo_name,
                    pit_base_name,
                    result,
                    elapsed_ms: start.elapsed().as_secs_f64() * 1000.0,
                }),
            }
        }

        JobRequest::ComputeOverdig {
            actual_name,
            actual,
            design_name,
            design,
            tolerance_m,
            boundaries,
        } => {
            if is_cancelled(cancel) {
                return JobOutcome::Cancelled {
                    job_id,
                    stage: "Overdig/Underdig".to_string(),
                };
            }
            send_progress(
                progress_tx,
                job_id,
                0.20,
                "Overdig / Underdig",
                format!("Comparing {actual_name} vs {design_name} (±{tolerance_m:.3} m)..."),
            );
            let result = match compute_overdig_underdig(
                &actual,
                &design,
                tolerance_m,
                boundaries.as_deref(),
            ) {
                Ok(r) => r,
                Err(e) => {
                    return JobOutcome::Failed {
                        job_id,
                        error: e.to_string(),
                    };
                }
            };
            if is_cancelled(cancel) {
                return JobOutcome::Cancelled {
                    job_id,
                    stage: "Overdig/Underdig".to_string(),
                };
            }
            send_progress(
                progress_tx,
                job_id,
                1.0,
                "Complete",
                "Overdig/Underdig finished.",
            );
            JobOutcome::Completed {
                job_id,
                result: Box::new(JobResult::OverdigComputed {
                    actual_name,
                    design_name,
                    result,
                    elapsed_ms: start.elapsed().as_secs_f64() * 1000.0,
                }),
            }
        }

        JobRequest::SliceCrossSection {
            line,
            topo,
            pit_base,
            seams,
            extra_surfaces,
        } => {
            if is_cancelled(cancel) {
                return JobOutcome::Cancelled {
                    job_id,
                    stage: "Cross-Section".to_string(),
                };
            }
            send_progress(
                progress_tx,
                job_id,
                0.20,
                "Slicing Cross-Section",
                format!(
                    "Slicing {:.1} m cut line across {} seam(s)...",
                    line.total_length(),
                    seams.len()
                ),
            );
            let topo_ref = topo
                .as_ref()
                .map(|(name, mesh, bvh)| (name.as_str(), mesh, bvh));
            let base_ref = pit_base
                .as_ref()
                .map(|(name, mesh, bvh)| (name.as_str(), mesh, bvh));
            let seam_specs: Vec<SeamSectionSpec<'_>> = seams
                .iter()
                .map(|s| SeamSectionSpec {
                    name: s.name.as_str(),
                    roof: &s.roof,
                    roof_bvh: &s.roof_bvh,
                    floor: &s.floor,
                    floor_bvh: &s.floor_bvh,
                })
                .collect();

            let result = slice_multi_seam_section(&line, topo_ref, base_ref, &seam_specs);

            if is_cancelled(cancel) {
                return JobOutcome::Cancelled {
                    job_id,
                    stage: "Cross-Section".to_string(),
                };
            }

            let mut extra_profiles = Vec::with_capacity(extra_surfaces.len());
            let extra_total = extra_surfaces.len().max(1);
            for (idx, surf) in extra_surfaces.iter().enumerate() {
                if is_cancelled(cancel) {
                    return JobOutcome::Cancelled {
                        job_id,
                        stage: "Cross-Section".to_string(),
                    };
                }
                let frac = 0.50 + 0.45 * ((idx + 1) as f32 / extra_total as f32);
                send_progress(
                    progress_tx,
                    job_id,
                    frac,
                    "Slicing surfaces",
                    format!("Slicing '{}'...", surf.name),
                );
                let prof = slice_surface_with_bvh(&surf.name, &surf.mesh, &surf.bvh, &line);
                extra_profiles.push((surf.name.clone(), surf.color, prof));
            }

            send_progress(
                progress_tx,
                job_id,
                1.0,
                "Complete",
                "Cross-section sliced.",
            );
            JobOutcome::Completed {
                job_id,
                result: Box::new(JobResult::CrossSectionSliced {
                    result,
                    extra_profiles,
                    elapsed_ms: start.elapsed().as_secs_f64() * 1000.0,
                }),
            }
        }
    }
}

/// Shared file loader for DXF / CSV / `.dat` used by both synchronous helpers and background jobs.
pub(crate) fn load_raw_file(
    path: &Path,
) -> Result<(RawImportData, havex_io::DiagnosticReport), IoError> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();

    match ext.as_str() {
        "dxf" => read_dxf_file(path, &DxfReadOptions::default()),
        "dat" => read_ascii_file(path, &AsciiFormatConfig::dat_survey()),
        _ => read_ascii_file(path, &AsciiFormatConfig::csv_xyz()),
    }
}
