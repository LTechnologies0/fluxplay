//! Background soft-RGBA pump — keeps `mpv_render_context_render` off the iced UI thread.
//!
//! Soft present at 1080p+ is otherwise blocked by UI-thread render + iced texture upload
//! (~100–200 ms/frame). The pump renders into a slot; `pull_video_frame` only swaps.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use crate::mpv_ffi::LibMpv;
use fluxplay_core::profile_scope;

pub struct SoftFrame {
    pub w: u32,
    pub h: u32,
    pub pixels: Vec<u8>,
    pub gen: u64,
}

/// Shared state between UI and the soft render worker.
pub struct SoftPump {
    stop: Arc<AtomicBool>,
    want_w: Arc<AtomicU32>,
    want_h: Arc<AtomicU32>,
    /// Latest completed frame (UI takes ownership on pull).
    latest: Arc<Mutex<Option<SoftFrame>>>,
    /// Capacity pool fed by UI discards.
    recycle: Arc<Mutex<Option<Vec<u8>>>>,
    /// Generation of frame UI has already consumed (for needs_redraw).
    consumed_gen: Arc<AtomicU32>,
    produced_gen: Arc<AtomicU32>,
    /// Wake-up primitive: `set_target` / `stop` notifie, la boucle pump
    /// attend dessus avec timeout au lieu de `thread::sleep` actif.
    wake: Arc<(Mutex<()>, Condvar)>,
    join: Option<JoinHandle<()>>,
}

impl SoftPump {
    pub fn start(mpv: Arc<Mutex<LibMpv>>) -> Self {
        profile_scope!("fluxplay_player::soft_pump", "start");
        let frame_dirty = mpv
            .lock()
            .map(|g| g.frame_dirty_handle())
            .unwrap_or_else(|_| Arc::new(AtomicBool::new(true)));
        Self::start_with_dirty(mpv, frame_dirty)
    }

    /// Start with a pre-shared dirty flag — the pump loop never takes the mpv
    /// lock just to check dirtiness (lock-free fast path).
    pub fn start_with_dirty(mpv: Arc<Mutex<LibMpv>>, frame_dirty: Arc<AtomicBool>) -> Self {
        profile_scope!("fluxplay_player::soft_pump", "start_with_dirty");
        let stop = Arc::new(AtomicBool::new(false));
        let want_w = Arc::new(AtomicU32::new(1280));
        let want_h = Arc::new(AtomicU32::new(720));
        let latest = Arc::new(Mutex::new(None));
        let recycle = Arc::new(Mutex::new(None));
        let consumed_gen = Arc::new(AtomicU32::new(0));
        let produced_gen = Arc::new(AtomicU32::new(0));
        let wake = Arc::new((Mutex::new(()), Condvar::new()));

        let stop_t = Arc::clone(&stop);
        let want_w_t = Arc::clone(&want_w);
        let want_h_t = Arc::clone(&want_h);
        let latest_t = Arc::clone(&latest);
        let recycle_t = Arc::clone(&recycle);
        let produced_t = Arc::clone(&produced_gen);
        let mpv_t = Arc::clone(&mpv);
        let wake_t = Arc::clone(&wake);

        let join = thread::Builder::new()
            .name("fp-soft-pump".into())
            .spawn(move || {
                let mut local_gen: u64 = 0;
                let mut local_recycle: Option<Vec<u8>> = None;
                while !stop_t.load(Ordering::Acquire) {
                    let w = (want_w_t.load(Ordering::Relaxed).clamp(2, 3840) & !1).max(2);
                    let h = (want_h_t.load(Ordering::Relaxed).clamp(2, 2160) & !1).max(2);

                    // Check pending / dirty without holding mpv lock.
                    let pending = latest_t.lock().map(|g| g.is_some()).unwrap_or(true);
                    // Lock-free dirty read (shared atomic) — the old path locked the
                    // mpv Mutex here 250-500×/s and stalled UI property reads.
                    let needs = frame_dirty.load(Ordering::Acquire);
                    // One frame in hand until the UI takes it. Overwriting the slot
                    // dropped pictures and made soft mpv surge then hitch.
                    if pending || !needs {
                        // Attendre efficacement au lieu de tourner : réveillé par
                        // `set_target`/`stop`, ou par timeout (reprise du polling
                        // `frame_dirty` depuis mpv).
                        let (lock, cvar) = &*wake_t;
                        let _ = cvar.wait_timeout(lock.lock().unwrap(), Duration::from_millis(10));
                        continue;
                    }

                    if let Ok(mut slot) = recycle_t.lock() {
                        if let Some(buf) = slot.take() {
                            local_recycle = Some(buf);
                        }
                    }

                    let rendered = {
                        let mut guard = match mpv_t.lock() {
                            Ok(g) => g,
                            Err(_) => break,
                        };
                        if let Some(buf) = local_recycle.take() {
                            guard.recycle_sw_rgba(buf);
                        }
                        guard.render_sw_rgba(w, h)
                    };

                    match rendered {
                        Some(pixels) => {
                            local_gen = local_gen.wrapping_add(1);
                            let gen_u32 = (local_gen & 0xffff_ffff) as u32;
                            produced_t.store(gen_u32, Ordering::Release);
                            if let Ok(mut slot) = latest_t.lock() {
                                slot.replace(SoftFrame {
                                    w,
                                    h,
                                    pixels,
                                    gen: local_gen,
                                });
                            }
                            // Brief yield so UI can take the frame / lock mpv props.
                            thread::yield_now();
                        }
                        None => {
                            // Pas de frame dispo : attente efficace plutôt que sleep actif.
                            let (lock, cvar) = &*wake_t;
                            let _ =
                                cvar.wait_timeout(lock.lock().unwrap(), Duration::from_millis(10));
                        }
                    }
                }
            })
            .map_err(|e| {
                tracing::error!(error = %e, "soft-pump thread::spawn failed — soft video disabled");
                e
            })
            .ok();

        Self {
            stop,
            want_w,
            want_h,
            latest,
            recycle,
            consumed_gen,
            produced_gen,
            wake,
            join,
        }
    }

    pub fn set_target(&self, w: u32, h: u32) {
        let nw = (w.clamp(2, 3840) & !1).max(2);
        let nh = (h.clamp(2, 2160) & !1).max(2);
        let pw = self.want_w.load(Ordering::Relaxed);
        let ph = self.want_h.load(Ordering::Relaxed);
        // Hysteresis: avoid SoftPump realloc thrash on ±16px layout jitter.
        if pw > 0 && ph > 0 {
            let dw = (pw as i32 - nw as i32).unsigned_abs();
            let dh = (ph as i32 - nh as i32).unsigned_abs();
            if dw <= 16 && dh <= 16 {
                return;
            }
            let aspect_ok = (pw >= ph) == (nw >= nh);
            if aspect_ok {
                let frw = ((nw as f32 - pw as f32) / pw as f32).abs();
                let frh = ((nh as f32 - ph as f32) / ph as f32).abs();
                if frw < 0.08 && frh < 0.08 {
                    return;
                }
            }
        }
        self.want_w.store(nw, Ordering::Relaxed);
        self.want_h.store(nh, Ordering::Relaxed);
        // Réveille la boucle pump pour qu'elle reprenne avec la nouvelle taille.
        let (lock, cvar) = &*self.wake;
        if let Ok(g) = lock.lock() {
            drop(g);
            cvar.notify_all();
        }
    }

    pub fn needs_redraw(&self) -> bool {
        let p = self.produced_gen.load(Ordering::Acquire);
        let c = self.consumed_gen.load(Ordering::Acquire);
        p != c
    }

    /// Take the latest frame if newer than last consume (or any pending).
    pub fn take_frame(&self) -> Option<(u32, u32, Vec<u8>)> {
        profile_scope!("fluxplay_player::soft_pump", "take_frame");
        let mut slot = self.latest.lock().ok()?;
        let frame = slot.take()?;
        self.consumed_gen
            .store((frame.gen & 0xffff_ffff) as u32, Ordering::Release);
        Some((frame.w, frame.h, frame.pixels))
    }

    pub fn offer_recycle(&self, buf: Vec<u8>) {
        if let Ok(mut slot) = self.recycle.lock() {
            let take = slot
                .as_ref()
                .map(|b| b.capacity() < buf.capacity())
                .unwrap_or(true);
            if take {
                *slot = Some(buf);
            }
        }
    }

    /// Arrête le boucle pump et attend sa fin (join).
    ///
    /// Le thread pump vérifie `stop` au début de chaque itération et attend au
    /// plus ~10 ms sur le condition variable. Il relâche le verrou mpv après
    /// chaque rendu (quelques ms), donc ce join bloque l'UI moins de ~10 ms.
    /// C'est indispensable pour éviter un use-after-free : `LibMpv` ne doit
    /// pas être détruit (shutdown) tant que le pump peut encore appeler
    /// `render_sw_rgba` dessus.
    fn stop_inner(&mut self) {
        self.stop.store(true, Ordering::Release);
        // Réveille la boucle pump pour qu'elle voie stop == true et sorte.
        let (lock, cvar) = &*self.wake;
        if let Ok(g) = lock.lock() {
            drop(g);
            cvar.notify_all();
        }
        if let Some(h) = self.join.take() {
            // Le pump ne touche plus LibMpv après ce point. join() est safe
            // car le thread sort en <10 ms (stop == true, verrou mpv relâché
            // à chaque itération).
            let _ = h.join();
        }
    }

    /// Arrête le pump et consume self. À appeler **avant** de détruire `LibMpv`.
    pub fn stop(mut self) {
        profile_scope!("fluxplay_player::soft_pump", "stop");
        self.stop_inner();
        // self est droppé en fin de fonction → Drop::drop ré-appelle stop_inner()
        // mais self.join est déjà None, donc c'est un no-op.
    }
}

impl Drop for SoftPump {
    fn drop(&mut self) {
        self.stop_inner();
    }
}
