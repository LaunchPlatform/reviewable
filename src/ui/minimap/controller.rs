//! One cancellable minimap per code viewport, independent of the document's origin.
use crate::ui::{FileHighlights, SourceDocument};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
    mpsc,
};

impl crate::ui::MinimapSourceKey {
    pub(in crate::ui) fn for_document(
        center: &SourceDocument,
        highlights: Option<&FileHighlights>,
        mode: crate::ui::DiffMode,
        shade: crate::ui::appearance::Shade,
    ) -> Option<Self> {
        match center {
            SourceDocument::None => None,
            SourceDocument::Diff { path, parsed, .. } => {
                if crate::diff::empty_diff_message(parsed).is_some() {
                    return None;
                }
                let layout = if mode == crate::ui::DiffMode::Split {
                    crate::diff::DiffLayout::Split
                } else {
                    crate::diff::DiffLayout::Unified
                };
                let (new_side, old_side) =
                    highlights
                        .filter(|hl| hl.path == *path)
                        .map_or((None, None), |hl| {
                            (
                                hl.new_side
                                    .as_ref()
                                    .filter(|v| {
                                        parsed.sources.is_none() || v.source_lines.is_none()
                                    })
                                    .map(Arc::clone),
                                hl.old_side
                                    .as_ref()
                                    .filter(|v| {
                                        parsed.sources.is_none() || v.source_lines.is_none()
                                    })
                                    .map(Arc::clone),
                            )
                        });
                Some(Self::Diff {
                    shade,
                    parsed: Arc::clone(parsed),
                    layout,
                    new_side,
                    old_side,
                })
            }
            SourceDocument::File { path, lines, .. } => {
                if lines.is_empty() {
                    return None;
                }
                let colored = highlights
                    .filter(|hl| hl.path == *path)
                    .and_then(|hl| hl.new_side.as_ref().map(Arc::clone));
                Some(Self::File {
                    shade,
                    lines: Arc::clone(lines),
                    colored,
                })
            }
        }
    }
}

impl Drop for crate::ui::DocumentMinimap {
    fn drop(&mut self) {
        self.stop();
    }
}

impl crate::ui::DocumentMinimap {
    fn stop(&mut self) {
        if let Some(wait) = self.wait.take() {
            wait.cancel.store(true, Ordering::Relaxed);
        }
        self.generation = self.generation.saturating_add(1);
    }

    pub(in crate::ui) fn cancel_minimap(&mut self) {
        self.stop();
        self.source = None;
        self.cancelled_doc = None;
        self.data = None;
        self.alternate = None;
    }

    pub(in crate::ui) fn cancel_by_user(&mut self) {
        self.stop();
        self.cancelled_doc = self.source.clone();
    }

    // A layout toggle changes hit testing immediately, even if a highlight
    // refresh is in flight. Both layouts belong to one worker generation.
    fn select_layout(&mut self) {
        let split = matches!(
            self.source,
            Some(crate::ui::MinimapSourceKey::Diff {
                layout: crate::diff::DiffLayout::Split,
                ..
            })
        );
        if self
            .data
            .as_ref()
            .is_some_and(|data| (data.mode == super::MinimapMode::Split) != split)
        {
            std::mem::swap(&mut self.data, &mut self.alternate);
        }
    }

    pub(in crate::ui) fn minimap_load_state(&self) -> crate::ui::minimap::MinimapLoadState {
        if self
            .wait
            .as_ref()
            .is_some_and(crate::ui::MinimapWait::progress_visible)
        {
            crate::ui::minimap::MinimapLoadState::Loading
        } else {
            crate::ui::minimap::MinimapLoadState::Idle
        }
    }

    pub(in crate::ui) fn sync(
        &mut self,
        next: Option<crate::ui::MinimapSourceKey>,
        ctx: &egui::Context,
    ) {
        let Some(next) = next else {
            self.cancel_minimap();
            return;
        };
        if self
            .cancelled_doc
            .as_ref()
            .is_some_and(|cancelled| cancelled.same_document(&next))
        {
            self.source = Some(next);
            return;
        }
        self.cancelled_doc = None;
        if self
            .source
            .as_ref()
            .is_some_and(|current| current.same_raster_inputs(&next))
            && (self.wait.is_some() || self.data.is_some())
        {
            self.source = Some(next);
            self.select_layout();
            return;
        }
        let keep_existing = self
            .source
            .as_ref()
            .is_some_and(|current| current.same_body(&next));
        if !keep_existing {
            self.data = None;
            self.alternate = None;
        }
        self.source = Some(next.clone());
        self.select_layout();
        self.start_minimap(next, ctx);
    }

    fn start_minimap(&mut self, source: crate::ui::MinimapSourceKey, ctx: &egui::Context) {
        self.stop();
        let generation = self.generation;
        let shade = source.shade();
        let input = match source {
            crate::ui::MinimapSourceKey::Diff {
                shade: _,
                parsed,
                layout,
                new_side,
                old_side,
            } => crate::ui::minimap::MinimapInput::Diff {
                parsed,
                layout,
                new_side,
                old_side,
            },
            crate::ui::MinimapSourceKey::File { lines, colored, .. } => {
                crate::ui::minimap::MinimapInput::File { lines, colored }
            }
        };
        let cancel = Arc::new(AtomicBool::new(false));
        let worker_cancel = Arc::clone(&cancel);
        let (tx, rx) = mpsc::channel();
        let notify = ctx.clone();
        match std::thread::Builder::new()
            .name("reviewable-minimap".to_owned())
            .spawn(move || {
                let started_at = std::time::Instant::now();
                let mut notified_slow = false;
                let progress_tx = tx.clone();
                let progress_notify = notify.clone();
                let mut on_tick = || {
                    if !notified_slow
                        && started_at.elapsed() >= crate::ui::app::MINIMAP_PROGRESS_DELAY
                    {
                        notified_slow = true;
                        let _ = progress_tx.send(crate::ui::MinimapUpdate::Slow);
                        progress_notify.request_repaint();
                    }
                };
                let msg = match super::build_minimap_with_tick(
                    generation,
                    &input,
                    &worker_cancel,
                    &mut on_tick,
                    shade,
                ) {
                    Some((data, alternate)) => crate::ui::MinimapUpdate::Done(data, alternate),
                    None => crate::ui::MinimapUpdate::Cancelled,
                };
                let _ = tx.send(msg);
                notify.request_repaint();
            }) {
            Ok(_) => {
                self.wait = Some(crate::ui::MinimapWait {
                    generation,
                    progress_visible: false,
                    cancel,
                    rx,
                });
            }
            Err(_) => {
                self.wait = None;
            }
        }
    }

    pub(in crate::ui) fn poll_minimap(&mut self, ctx: &egui::Context) {
        let mut updates = Vec::new();
        let mut disconnected = false;
        let generation = {
            let Some(wait) = &self.wait else {
                return;
            };
            loop {
                match wait.rx.try_recv() {
                    Ok(update) => updates.push(update),
                    Err(mpsc::TryRecvError::Empty) => break,
                    Err(mpsc::TryRecvError::Disconnected) => {
                        disconnected = true;
                        break;
                    }
                }
            }
            wait.generation
        };

        let mut woke = false;
        for update in updates {
            match update {
                crate::ui::MinimapUpdate::Slow => {
                    if let Some(wait) = &mut self.wait
                        && wait.generation == generation
                    {
                        wait.progress_visible = true;
                        woke = true;
                    }
                }
                crate::ui::MinimapUpdate::Done(data, alternate) => {
                    self.wait = None;
                    if generation == self.generation {
                        self.data = Some(data);
                        self.alternate = alternate;
                        self.select_layout();
                    }
                    ctx.request_repaint();
                    return;
                }
                crate::ui::MinimapUpdate::Cancelled => {
                    self.wait = None;
                    ctx.request_repaint();
                    return;
                }
            }
        }

        if disconnected {
            self.wait = None;
            ctx.request_repaint();
            return;
        }

        if woke {
            ctx.request_repaint();
        }
    }
}
