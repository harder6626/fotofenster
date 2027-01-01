//! Videos mit AVPlayer (Hardware-Dekodierung) in einer nativen Ansicht über dem Fenster.

use eframe::egui::Rect;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{NSResponder, NSView};
use objc2_av_foundation::{AVPlayer, AVPlayerItem, AVPlayerItemStatus, AVURLAsset};
use objc2_av_kit::{AVPlayerView, AVPlayerViewControlsStyle};
use objc2_foundation::{NSDictionary, NSPoint, NSRect, NSSize, NSString, NSURL};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

use immich_api::Auth;

pub struct Video {
    /// Kurzes Live-Foto-Video: ohne Bedienleiste, endet von selbst.
    pub live: bool,
    view: Retained<AVPlayerView>,
    player: Retained<AVPlayer>,
    item: Retained<AVPlayerItem>,
}

impl Video {
    pub fn open(window: &impl HasWindowHandle, url: &str, auth: &Auth, live: bool) -> Option<Self> {
        let mtm = MainThreadMarker::new()?;
        let parent = content_view(window)?;
        let url = NSURL::URLWithString(&NSString::from_str(url))?;
        let (name, secret) = auth.header();
        let headers =
            NSDictionary::from_retained_objects(&[&*NSString::from_str(name)], &[NSString::from_str(secret)]);
        let headers: Retained<AnyObject> = Retained::into_super(Retained::into_super(headers));
        let options = NSDictionary::from_retained_objects(
            &[&*NSString::from_str("AVURLAssetHTTPHeaderFieldsKey")],
            &[headers],
        );
        // SAFETY: Aufrufe im Haupt-Thread (mtm), alle Objekte leben bis zum Ende des Blocks.
        unsafe {
            let asset = AVURLAsset::URLAssetWithURL_options(&url, Some(&options));
            let item = AVPlayerItem::playerItemWithAsset(&asset, mtm);
            let player = AVPlayer::playerWithPlayerItem(Some(&item), mtm);
            let view = AVPlayerView::initWithFrame(AVPlayerView::alloc(mtm), NSRect::ZERO);
            view.setPlayer(Some(&player));
            view.setControlsStyle(if live {
                AVPlayerViewControlsStyle::None
            } else {
                AVPlayerViewControlsStyle::Floating
            });
            view.setHidden(true);
            parent.addSubview(&view);
            player.play();
            Some(Self { live, view, player, item })
        }
    }

    /// Legt die Ansicht auf die angegebene Stelle im Fenster und gibt die Tastatur an die App zurück.
    pub fn place(&self, rect: Rect) {
        let frame = NSRect::new(
            NSPoint::new(rect.left().into(), rect.top().into()),
            NSSize::new(rect.width().into(), rect.height().into()),
        );
        if self.view.frame() != frame {
            self.view.setFrame(frame);
        }
        // Erst zeigen, wenn das erste Bild da ist; bis dahin sieht man die Vorschau.
        // SAFETY: Haupt-Thread, die Ansicht lebt.
        if self.view.isHidden() && unsafe { self.view.isReadyForDisplay() } {
            self.view.setHidden(false);
        }
        // SAFETY: Haupt-Thread; superview ist die Ansicht von winit.
        if let (Some(window), Some(parent)) = (self.view.window(), unsafe { self.view.superview() }) {
            let parent: &NSResponder = &parent;
            if window.firstResponder().is_none_or(|r| !std::ptr::eq::<NSResponder>(&*r, parent)) {
                window.makeFirstResponder(Some(parent));
            }
        }
    }

    #[cfg(feature = "devtools")]
    pub fn log(&self) {
        // SAFETY: Haupt-Thread, alle Objekte leben.
        let (t, d) = unsafe { (self.item.currentTime().seconds(), self.item.duration().seconds()) };
        println!("VIDEO sichtbar={} t={t:.2}/{d:.2}", self.visible());
    }

    /// Macht Platz für einen Dialog; [`Self::place`] zeigt die Ansicht wieder.
    pub fn hide(&self) {
        if self.visible() {
            // SAFETY: Haupt-Thread, der Player lebt.
            unsafe { self.player.pause() };
            self.view.setHidden(true);
        }
    }

    pub fn toggle(&self) {
        // SAFETY: Haupt-Thread, der Player lebt.
        unsafe { if self.player.rate() == 0.0 { self.player.play() } else { self.player.pause() } }
    }

    pub fn visible(&self) -> bool {
        !self.view.isHidden()
    }

    pub fn failed(&self) -> bool {
        // SAFETY: Haupt-Thread, das Element lebt.
        unsafe { self.item.status() == AVPlayerItemStatus::Failed }
    }

    pub fn finished(&self) -> bool {
        // SAFETY: Haupt-Thread, das Element lebt; Dauer kann NaN sein, dann ist der Vergleich falsch.
        unsafe { self.item.currentTime().seconds() >= self.item.duration().seconds() - 0.03 }
    }
}

impl Drop for Video {
    fn drop(&mut self) {
        // SAFETY: Haupt-Thread, Video wird nur dort gehalten.
        unsafe {
            self.player.pause();
            self.view.setPlayer(None);
        }
        self.view.removeFromSuperview();
    }
}

fn content_view(window: &impl HasWindowHandle) -> Option<Retained<NSView>> {
    let RawWindowHandle::AppKit(handle) = window.window_handle().ok()?.as_raw() else { return None };
    // SAFETY: winit garantiert einen gültigen NSView, solange das Fenster offen ist.
    unsafe { Retained::retain(handle.ns_view.as_ptr().cast::<NSView>()) }
}
