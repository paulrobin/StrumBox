use super::clip::Clip;
use super::edits::SectionMarker;
use super::track::Track;
use super::Project;

/// Maximum undo steps kept in memory.
const MAX_UNDO_STEPS: usize = 25;

/// Reversible action stored on the project's undo stack.
pub enum UndoAction {
    RestoreTrackClips {
        track_id: usize,
        prev_clips: Vec<Clip>,
        description: String,
    },
    RestoreDeletedTrack {
        index: usize,
        track: Track,
        description: String,
    },
    RemoveAddedTrack {
        track_id: usize,
        description: String,
    },
    MoveTrack {
        from: usize,
        to: usize,
        description: String,
    },
    MoveClipBetweenTracks {
        src_track_id: usize,
        src_prev_clips: Vec<Clip>,
        dst_track_id: usize,
        dst_prev_clips: Vec<Clip>,
        description: String,
    },
    RestoreSections {
        prev_sections: Vec<SectionMarker>,
        description: String,
    },
}

impl UndoAction {
    pub fn description(&self) -> &str {
        match self {
            Self::RestoreTrackClips { description, .. } => description,
            Self::RestoreDeletedTrack { description, .. } => description,
            Self::RemoveAddedTrack { description, .. } => description,
            Self::MoveTrack { description, .. } => description,
            Self::MoveClipBetweenTracks { description, .. } => description,
            Self::RestoreSections { description, .. } => description,
        }
    }
}

impl Project {
    /// Snapshot all clips on `track_index` onto the undo stack (cheap O(1) per `Arc` audio buffer).
    pub fn push_track_clips_undo(&mut self, track_index: usize, verb: &str) {
        let Some(t) = self.tracks.get(track_index) else {
            return;
        };
        let desc = format!("{verb} on \"{}\"", t.name);
        self.push_undo(UndoAction::RestoreTrackClips {
            track_id: t.id,
            prev_clips: t.clips.clone(),
            description: desc,
        });
    }

    /// Push a pre-captured clip list snapshot onto the undo stack (used after interactive drags).
    pub fn push_captured_clips_undo(
        &mut self,
        track_id: usize,
        prev_clips: Vec<Clip>,
        description: String,
    ) {
        self.push_undo(UndoAction::RestoreTrackClips {
            track_id,
            prev_clips,
            description,
        });
    }

    pub(super) fn push_undo(&mut self, action: UndoAction) {
        if self.undo_stack.len() >= MAX_UNDO_STEPS {
            self.undo_stack.remove(0);
        }
        self.undo_stack.push(action);
    }

    pub fn can_undo(&self) -> bool {
        !self.undo_stack.is_empty()
    }

    pub fn next_undo_label(&self) -> Option<&str> {
        self.undo_stack.last().map(UndoAction::description)
    }

    pub fn undo(&mut self) -> Option<String> {
        let action = self.undo_stack.pop()?;
        self.dirty = true;
        match action {
            UndoAction::RestoreTrackClips {
                track_id,
                prev_clips,
                description,
            } => {
                if let Some((idx, t)) = self
                    .tracks
                    .iter_mut()
                    .enumerate()
                    .find(|(_, t)| t.id == track_id)
                {
                    t.clips = prev_clips;
                    t.clamp_all_bounds();
                    if !t.is_backing {
                        self.active_track = idx;
                    }
                }
                Some(format!("Undid {description}"))
            }
            UndoAction::RestoreDeletedTrack {
                index,
                track,
                description,
            } => {
                let insert_at = index.min(self.tracks.len());
                let is_backing = track.is_backing;
                self.tracks.insert(insert_at, track);
                if !is_backing {
                    self.active_track = insert_at;
                }
                Some(format!("Undid {description}"))
            }
            UndoAction::RemoveAddedTrack {
                track_id,
                description,
            } => {
                if self.tracks.len() > 1 {
                    if let Some(pos) = self.tracks.iter().position(|t| t.id == track_id) {
                        self.tracks.remove(pos);
                        if self.active_track >= self.tracks.len() {
                            self.active_track = self.tracks.len() - 1;
                        }
                    }
                }
                Some(format!("Undid {description}"))
            }
            UndoAction::MoveTrack {
                from,
                to,
                description,
            } => {
                if to < self.tracks.len() && from < self.tracks.len() {
                    let active_id = self.tracks[self.active_track].id;
                    let track = self.tracks.remove(to);
                    self.tracks.insert(from, track);
                    if let Some(new_active) = self.tracks.iter().position(|t| t.id == active_id) {
                        self.active_track = new_active;
                    }
                }
                Some(format!("Undid {description}"))
            }
            UndoAction::MoveClipBetweenTracks {
                src_track_id,
                src_prev_clips,
                dst_track_id,
                dst_prev_clips,
                description,
            } => {
                if let Some(src) = self.tracks.iter_mut().find(|t| t.id == src_track_id) {
                    src.clips = src_prev_clips;
                    src.clamp_all_bounds();
                }
                if let Some(dst) = self.tracks.iter_mut().find(|t| t.id == dst_track_id) {
                    dst.clips = dst_prev_clips;
                    dst.clamp_all_bounds();
                }
                self.selected_clip = None;
                Some(format!("Undid {description}"))
            }
            UndoAction::RestoreSections {
                prev_sections,
                description,
            } => {
                self.sections = prev_sections;
                Some(format!("Undid {description}"))
            }
        }
    }
}
