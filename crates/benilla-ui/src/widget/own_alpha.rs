//! A frame's alpha in a ClassicAPI client, as 3.x draws it: its own times its parent's drawn one.
//! 1.12 copies the byte down instead, so a child's own alpha goes with its parent's next change,
//! and a frame built or moved under a transparent one draws opaque.
//!
//! A default nameplate and everything under it keep 1.12's rule, but a child of the plate that set
//! its own alpha keeps it through the engine's fades: nameplate addons lay their frames over the
//! plate and set theirs once.
//!
//! A frame that ignores its parent's alpha draws at its own, and its children multiply by that;
//! one in a nameplate keeps the flag and draws as before.
//!
//! Follows ClassicAPI's `frame/Alpha.cpp`.

use super::{FrameHandle, WidgetArena};

/// `a` times `b` as fractions of 255, truncated.
fn product(a: u8, b: u8) -> u8 {
    (u16::from(a) * u16::from(b) / 255) as u8
}

impl WidgetArena {
    /// Mark `h` a default nameplate.
    pub(crate) fn mark_nameplate(&mut self, h: FrameHandle) {
        if let Some(f) = self.frame_mut(h) {
            f.nameplate = true;
        }
    }

    /// Whether `h` is a default nameplate or stands under one, at any depth.
    fn in_nameplate(&self, h: FrameHandle) -> bool {
        let mut at = Some(h);
        while let Some(f) = at.and_then(|at| self.frame(at)) {
            if f.nameplate {
                return true;
            }
            at = f.parent;
        }
        false
    }

    /// The byte `GetAlpha` answers: the frame's own, and in a nameplate the drawn one.
    pub(crate) fn own_alpha(&self, h: FrameHandle) -> Option<u8> {
        let f = self.frame(h)?;
        Some(if self.layer && !self.in_nameplate(h) {
            f.own_alpha.unwrap_or(255)
        } else {
            f.alpha
        })
    }

    /// The alpha setter: every write but a nameplate's own fade is the frame's own alpha.
    pub(super) fn set_own_alpha(&mut self, h: FrameHandle, alpha: u8) {
        let Some(f) = self.frame(h) else { return };
        if f.nameplate {
            self.fade_nameplate(h, alpha);
            return;
        }
        let absolute = self.in_nameplate(h);
        self.frame_mut(h).expect("just read it").own_alpha = Some(alpha);
        if absolute {
            self.copy_alpha(h, alpha);
        } else {
            self.draw_alpha(h);
        }
    }

    /// Whether `h` draws at its own alpha alone.
    pub(crate) fn ignores_parent_alpha(&self, h: FrameHandle) -> bool {
        self.frame(h).is_some_and(|f| f.ignores_parent_alpha)
    }

    /// Draw `h` at its own alpha alone, or at it times its parent's again.
    pub(crate) fn set_ignore_parent_alpha(&mut self, h: FrameHandle, ignore: bool) {
        let Some(f) = self
            .frame_mut(h)
            .filter(|f| f.ignores_parent_alpha != ignore)
        else {
            return;
        };
        f.ignores_parent_alpha = ignore;
        if !self.in_nameplate(h) {
            self.draw_alpha(h);
        }
    }

    /// `h` came under its parent, as it was made or by `SetParent`.
    pub(super) fn inherit_alpha(&mut self, h: FrameHandle) {
        if !self.in_nameplate(h) {
            self.draw_alpha(h);
        }
    }

    /// The drawn byte of `h` off its own alpha and its parent's drawn one, then of what it holds.
    fn draw_alpha(&mut self, h: FrameHandle) {
        let Some(f) = self.frame(h) else { return };
        let own = f.own_alpha.unwrap_or(255);
        let parent = f.parent.and_then(|p| self.frame(p));
        let drawn = match parent {
            Some(parent) if !f.ignores_parent_alpha => product(own, parent.alpha),
            _ => own,
        };
        if f.alpha == drawn {
            return;
        }
        let children = f.children.clone();
        self.frame_mut(h).expect("just read it").alpha = drawn;
        for child in children {
            if self.frame(child).is_some_and(|f| f.nameplate) {
                self.fade_nameplate(child, drawn);
            } else {
                self.draw_alpha(child);
            }
        }
    }

    /// The engine's fade of a default nameplate: the byte copied down as in 1.12, past each child
    /// with an alpha of its own.
    fn fade_nameplate(&mut self, h: FrameHandle, alpha: u8) {
        let Some(f) = self.frame_mut(h).filter(|f| f.alpha != alpha) else {
            return;
        };
        f.alpha = alpha;
        for child in f.children.clone() {
            if self.frame(child).is_some_and(|f| f.own_alpha.is_none()) {
                self.copy_alpha(child, alpha);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::widget::FrameKind;

    fn arena() -> WidgetArena {
        let mut a = WidgetArena::new();
        a.layer = true;
        a
    }

    /// The own and the drawn byte.
    fn bytes(a: &WidgetArena, h: FrameHandle) -> (u8, u8) {
        (a.own_alpha(h).unwrap(), a.frame(h).unwrap().alpha)
    }

    #[test]
    fn a_frame_draws_at_its_own_alpha_times_its_parents() {
        let mut a = arena();
        let parent = a.create(FrameKind::Frame, None, None);
        let child = a.create(FrameKind::Frame, None, Some(parent));
        let grandchild = a.create(FrameKind::Frame, None, Some(child));
        a.set_alpha(child, 128);
        assert_eq!(bytes(&a, grandchild), (255, 128));
        a.set_alpha(parent, 100);
        assert_eq!(bytes(&a, parent), (100, 100));
        assert_eq!(
            bytes(&a, child),
            (128, 50),
            "its own is kept, and truncates"
        );
        assert_eq!(bytes(&a, grandchild), (255, 50));
        a.set_alpha(parent, 255);
        assert_eq!(bytes(&a, child), (128, 128));

        // 1.12 copies the byte down and keeps nothing.
        a.layer = false;
        a.set_alpha(parent, 100);
        assert_eq!(bytes(&a, child), (100, 100));
    }

    #[test]
    fn a_frame_takes_its_drawn_alpha_from_the_parent_it_comes_under() {
        let mut a = arena();
        let clear = a.create(FrameKind::Frame, None, None);
        a.set_alpha(clear, 0);
        let made = a.create(FrameKind::Frame, None, Some(clear));
        assert_eq!(bytes(&a, made), (255, 0));
        let moved = a.create(FrameKind::Frame, None, None);
        let inside = a.create(FrameKind::Frame, None, Some(moved));
        a.set_alpha(moved, 200);
        a.reparent_finish(moved, Some(clear));
        assert_eq!(bytes(&a, moved), (200, 0));
        assert_eq!(bytes(&a, inside), (255, 0));
        a.reparent_finish(moved, None);
        assert_eq!(bytes(&a, moved), (200, 200));
        assert_eq!(bytes(&a, inside), (255, 200));
    }

    #[test]
    fn a_frame_that_ignores_its_parents_alpha_draws_at_its_own() {
        let mut a = arena();
        let parent = a.create(FrameKind::Frame, None, None);
        let child = a.create(FrameKind::Frame, None, Some(parent));
        let inside = a.create(FrameKind::Frame, None, Some(child));
        a.set_alpha(parent, 100);
        a.set_alpha(child, 128);
        assert_eq!(bytes(&a, inside), (255, 50));
        a.set_ignore_parent_alpha(child, true);
        assert!(a.ignores_parent_alpha(child) && !a.ignores_parent_alpha(inside));
        assert_eq!(bytes(&a, child), (128, 128));
        assert_eq!(
            bytes(&a, inside),
            (255, 128),
            "its children multiply by that"
        );
        a.set_alpha(parent, 0);
        assert_eq!(bytes(&a, inside), (255, 128));
        a.set_alpha(child, 200);
        assert_eq!(bytes(&a, inside), (255, 200));
        a.set_ignore_parent_alpha(child, false);
        assert_eq!(bytes(&a, child), (200, 0));
        assert_eq!(bytes(&a, inside), (255, 0));
    }

    #[test]
    fn a_nameplates_fade_leaves_an_overlay_its_own_alpha() {
        let mut a = arena();
        let world = a.create(FrameKind::WorldFrame, None, None);
        let plate = a.create(FrameKind::Button, None, Some(world));
        a.mark_nameplate(plate);
        let bar = a.create(FrameKind::StatusBar, None, Some(plate));
        let overlay = a.create(FrameKind::Frame, None, Some(plate));
        let part = a.create(FrameKind::Frame, None, Some(overlay));
        a.set_alpha(plate, 127);
        assert_eq!(a.frame(overlay).unwrap().alpha, 127, "it set none yet");
        a.set_alpha(overlay, 255);
        assert_eq!(bytes(&a, overlay), (255, 255), "absolute under a plate");
        assert_eq!(bytes(&a, part), (255, 255), "and copied down");
        a.set_alpha(plate, 255);
        a.set_alpha(plate, 127);
        assert_eq!(bytes(&a, bar), (127, 127), "the plate's own parts follow");
        assert_eq!(bytes(&a, overlay), (255, 255));
        assert_eq!(bytes(&a, part), (255, 255));
        let late = a.create(FrameKind::Frame, None, Some(plate));
        assert_eq!(bytes(&a, late), (255, 255), "no parent's alpha there");
        a.set_ignore_parent_alpha(bar, true);
        assert!(a.ignores_parent_alpha(bar));
        a.set_alpha(plate, 90);
        assert_eq!(bytes(&a, bar), (90, 90), "the flag counts for nothing");
    }
}
