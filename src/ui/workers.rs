use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver};

use eframe::egui;

use crate::audio::import::{decode_audio_file, ImportedAudio};
use crate::audio::resampler::INTERNAL_SAMPLE_RATE;
use crate::project::Project;
use crate::storage::{
    default_songs_dir, export_mix_wav, load_project_sb, save_snapshot_sb, ExportSummary,
    SaveSnapshot,
};

use super::drums::DrumDrawerState;
use super::StrumBoxApp;
pub(super) enum WorkerJob {
    Import(Receiver<Result<ImportedAudio, String>>),
    Save {
        rx: Receiver<Result<PathBuf, String>>,
        then_action: Option<PendingAction>,
    },
    Load(Receiver<Result<Project, String>>),
    Export(Receiver<Result<ExportSummary, String>>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum PendingAction {
    NewSong,
    OpenSong,
}


impl StrumBoxApp {
    pub(super) fn request_new_song(&mut self) {
        if self.is_worker_busy() {
            return;
        }
        self.clip_drag = None;
        self.stop_all();
        if self.project.dirty && self.project.has_any_audio() {
            self.pending_confirm = Some(PendingAction::NewSong);
        } else {
            self.execute_new_song();
        }
    }

    pub(super) fn execute_new_song(&mut self) {
        self.stop_all();
        self.project = Project::new();
        self.drum_drawer = DrumDrawerState::new();
        self.fx_drawer_track_id = None;
        self.mixer_desk.clear();
        self.timeline_zoom = 1.0;
        self.timeline_scroll_x = 0.0;
        self.sync_metronome_to_audio();
        self.sync_drums_to_audio();
        self.sync_master_to_audio();
        self.sync_mix_to_audio();
        self.sync_live_fx_to_audio();
        self.audio.seek_playback(0);
        self.status_notice = Some("Started a fresh blank song!".into());
    }

    pub(super) fn request_open_song(&mut self) {
        if self.is_worker_busy() {
            return;
        }
        self.clip_drag = None;
        self.stop_all();
        if self.project.dirty && self.project.has_any_audio() {
            self.pending_confirm = Some(PendingAction::OpenSong);
        } else {
            self.open_song_dialog();
        }
    }

    pub(super) fn open_song_dialog(&mut self) {
        let dir = default_songs_dir();
        let file = rfd::FileDialog::new()
            .set_title("Open a StrumBox Song (.sb)")
            .set_directory(&dir)
            .add_filter("StrumBox Song (*.sb)", &["sb"])
            .pick_file();

        let Some(path) = file else {
            return;
        };

        let fname = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("song.sb")
            .to_string();
        self.status_notice = Some(format!("Opening \"{fname}\"..."));

        let (tx, rx) = mpsc::channel();
        self.worker = Some(WorkerJob::Load(rx));
        std::thread::spawn(move || {
            let res = load_project_sb(&path);
            let _ = tx.send(res);
        });
    }

    pub(super) fn save_song(&mut self, force_save_as: bool, then_action: Option<PendingAction>) {
        if self.is_worker_busy() {
            return;
        }
        self.clip_drag = None;
        self.stop_all();

        let target_path = if !force_save_as {
            self.project.current_file.clone()
        } else {
            None
        };

        let path = match target_path {
            Some(existing) => existing,
            None => {
                let dir = default_songs_dir();
                let default_name = format!("{}.sb", self.project.safe_file_stem());
                let picked = rfd::FileDialog::new()
                    .set_title("Save StrumBox Song (.sb)")
                    .set_directory(&dir)
                    .set_file_name(&default_name)
                    .add_filter("StrumBox Song (*.sb)", &["sb"])
                    .save_file();
                let Some(mut p) = picked else {
                    return;
                };
                if p.extension().is_none() {
                    p.set_extension("sb");
                }
                p
            }
        };

        let fname = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("song.sb")
            .to_string();
        self.status_notice = Some(format!("Saving \"{fname}\"..."));

        let snapshot = SaveSnapshot::from_project(&self.project);
        let (tx, rx) = mpsc::channel();
        self.worker = Some(WorkerJob::Save { rx, then_action });
        std::thread::spawn(move || {
            let res = save_snapshot_sb(&snapshot, &path);
            let _ = tx.send(res);
        });
    }

    pub(super) fn open_backing_track_dialog(&mut self) {
        if self.is_worker_busy() {
            return;
        }
        self.clip_drag = None;
        self.stop_all();

        let file = rfd::FileDialog::new()
            .set_title("Pick a Backing Track (.MP3 or .WAV)")
            .add_filter("Audio Files (MP3, WAV)", &["mp3", "wav"])
            .pick_file();

        let Some(path) = file else {
            return;
        };

        let fname = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("backing track")
            .to_string();
        self.status_notice = Some(format!("Loading \"{fname}\"..."));

        let (tx, rx) = mpsc::channel();
        self.worker = Some(WorkerJob::Import(rx));
        std::thread::spawn(move || {
            let res = decode_audio_file(&path);
            let _ = tx.send(res);
        });
    }

    pub(super) fn export_song_dialog(&mut self) {
        if self.is_worker_busy() {
            return;
        }
        self.clip_drag = None;
        self.stop_all();

        if !self.project.has_any_audio() && !self.project.drums.enabled {
            self.status_notice =
                Some("Record some guitar or turn on Drums before exporting a WAV!".into());
            return;
        }

        let dir = default_songs_dir();
        let default_name = format!("{}.wav", self.project.safe_file_stem());
        let picked = rfd::FileDialog::new()
            .set_title("Export Mixed Song (.WAV)")
            .set_directory(&dir)
            .set_file_name(&default_name)
            .add_filter("WAV Audio (*.wav)", &["wav"])
            .save_file();

        let Some(mut path) = picked else {
            return;
        };
        if path.extension().is_none() {
            path.set_extension("wav");
        }

        let fname = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("song.wav")
            .to_string();
        self.status_notice = Some(format!("Exporting \"{fname}\"..."));

        let mix = self.project.build_mix_snapshot();
        let bpm = self.project.bpm;
        let master = self.project.master;
        let live_drums = if self.project.drums.enabled {
            Some((self.project.drums.clone(), bpm))
        } else {
            None
        };
        let (tx, rx) = mpsc::channel();
        self.worker = Some(WorkerJob::Export(rx));
        std::thread::spawn(move || {
            let res = export_mix_wav(mix, bpm, live_drums, master, &path);
            let _ = tx.send(res);
        });
    }

    pub(super) fn poll_worker(&mut self) {
        let Some(job) = self.worker.take() else {
            return;
        };

        match job {
            WorkerJob::Import(rx) => match rx.try_recv() {
                Ok(Ok(imported)) => {
                    let secs = imported.left.len() as f64 / INTERNAL_SAMPLE_RATE as f64;
                    let ch_desc = if imported.right.is_some() {
                        "stereo"
                    } else {
                        "mono"
                    };
                    let track_name = imported.name.clone();
                    self.project
                        .add_backing_track(imported.name, imported.left, imported.right);
                    self.mix_dirty = true;
                    self.sync_mix_to_audio();
                    self.status_notice = Some(format!(
                        "Loaded \"{track_name}\" ({secs:.1}s {ch_desc}) — ready to jam!"
                    ));
                }
                Ok(Err(err)) => {
                    self.status_notice = Some(format!("Could not import backing track: {err}"));
                }
                Err(mpsc::TryRecvError::Empty) => {
                    self.worker = Some(WorkerJob::Import(rx));
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.status_notice = Some("Backing track import stopped unexpectedly.".into());
                }
            },
            WorkerJob::Save { rx, then_action } => match rx.try_recv() {
                Ok(Ok(saved_path)) => {
                    if let Some(stem) = saved_path.file_stem().and_then(|s| s.to_str()) {
                        self.project.name = stem.to_string();
                    }
                    let fname = saved_path
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("song.sb")
                        .to_string();
                    self.project.current_file = Some(saved_path);
                    self.project.dirty = false;
                    self.status_notice = Some(format!("Saved \"{fname}\"!"));

                    match then_action {
                        Some(PendingAction::NewSong) => self.execute_new_song(),
                        Some(PendingAction::OpenSong) => self.open_song_dialog(),
                        None => {}
                    }
                }
                Ok(Err(err)) => {
                    self.status_notice = Some(format!("Save failed: {err}"));
                }
                Err(mpsc::TryRecvError::Empty) => {
                    self.worker = Some(WorkerJob::Save { rx, then_action });
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.status_notice = Some("Save stopped unexpectedly.".into());
                }
            },
            WorkerJob::Load(rx) => match rx.try_recv() {
                Ok(Ok(loaded)) => {
                    let count = loaded.tracks.len();
                    let name = loaded.name.clone();
                    self.project = loaded;
                    self.drum_drawer = DrumDrawerState::new();
                    self.drum_drawer.preset_label = "Saved Beat".to_string();
                    self.fx_drawer_track_id = None;
                    self.mixer_desk.clear();
                    self.timeline_zoom = 1.0;
                    self.sync_metronome_to_audio();
                    self.sync_drums_to_audio();
                    self.sync_master_to_audio();
                    self.sync_mix_to_audio();
                    self.sync_live_fx_to_audio();
                    self.audio.seek_playback(0);
                    self.status_notice =
                        Some(format!("Opened \"{name}.sb\" ({count} tracks)!"));
                }
                Ok(Err(err)) => {
                    self.status_notice = Some(format!("Could not open song: {err}"));
                }
                Err(mpsc::TryRecvError::Empty) => {
                    self.worker = Some(WorkerJob::Load(rx));
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.status_notice = Some("Open song stopped unexpectedly.".into());
                }
            },
            WorkerJob::Export(rx) => match rx.try_recv() {
                Ok(Ok(summary)) => {
                    let fname = summary
                        .path
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("song.wav");
                    self.status_notice = Some(format!(
                        "Exported \"{fname}\" ({:.1}s, {} tracks)!",
                        summary.duration_secs, summary.audible_tracks
                    ));
                }
                Ok(Err(err)) => {
                    self.status_notice = Some(format!("Export failed: {err}"));
                }
                Err(mpsc::TryRecvError::Empty) => {
                    self.worker = Some(WorkerJob::Export(rx));
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.status_notice = Some("Export stopped unexpectedly.".into());
                }
            },
        }
    }

    pub(super) fn poll_updater(&mut self, ctx: &egui::Context) {
        if let Some(rx) = self.update_check_rx.take() {
            match rx.try_recv() {
                Ok(info) => {
                    self.available_update = info;
                }
                Err(mpsc::TryRecvError::Empty) => {
                    self.update_check_rx = Some(rx);
                }
                Err(mpsc::TryRecvError::Disconnected) => {}
            }
        }

        if let Some(rx) = self.upgrade_rx.take() {
            match rx.try_recv() {
                Ok(Ok(())) => {
                    self.stop_all();
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
                Ok(Err(err)) => {
                    self.status_notice = Some(format!("Upgrade failed: {err}"));
                }
                Err(mpsc::TryRecvError::Empty) => {
                    self.upgrade_rx = Some(rx);
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.status_notice = Some("Upgrade stopped unexpectedly.".into());
                }
            }
        }
    }

    // ------------------------------------------------------------------
    // UI Sections
    // ------------------------------------------------------------------

}
