//! Where a colour lane's final pass lands, for the FFXGlow combine ([`crate::ffx_glow`]) and the UI
//! gamma decode (`benilla_app::ui_gamma`). By default a [`CameraOutputMode::Write`] camera's lands in
//! the ping-pong, which bevy's `upscaling` blit then copies to the target, honouring a bake's clear
//! colour and viewport. That blit is a copy of the whole window, so [`OutputBlit`] takes it off the
//! two cameras that need none: the UI camera's final pass writes the swapchain itself, and nothing
//! reads the world camera's target. Both stay `Write`: a [`CameraOutputMode::Skip`] camera gets no
//! output texture from bevy, and a window no `Write` camera targets no swapchain texture, so nothing
//! presents. A world view the UI camera claims (`ffx_glow::FfxBackdrop`) resolves no final pass: its
//! combine is the first draw of that camera's main pass.

use bevy::camera::CameraOutputMode;
use bevy::color::LinearRgba;
use bevy::core_pipeline::upscaling::upscaling;
use bevy::core_pipeline::{Core2d, Core2dSystems, Core3d, Core3dSystems};
use bevy::ecs::schedule::ScheduleCleanupPolicy;
use bevy::prelude::*;
use bevy::render::camera::ExtractedCamera;
use bevy::render::extract_component::{ExtractComponent, ExtractComponentPlugin};
use bevy::render::render_resource::{
    Operations, RenderPassColorAttachment, TextureFormat, TextureView,
};
use bevy::render::renderer::ViewQuery;
use bevy::render::view::ViewTarget;
use bevy::render::RenderApp;

/// How a camera's picture reaches its target without bevy's `upscaling` blit; a camera without it is
/// blitted.
#[derive(Component, Clone, Copy, Debug, PartialEq, Eq, ExtractComponent)]
#[extract_app(bevy::render::RenderApp)]
pub enum OutputBlit {
    /// The final pass writes the target. A frame whose final pass did not run, as while its pipeline
    /// compiles, is blitted, so the target never shows what nothing wrote.
    FinalPassWrites,
    /// Nothing reads the target.
    Unread,
}

/// One final pass's source and destination for one view: [`Self::format`] at prepare for the
/// pipeline, [`Self::resolve`] in the node for the pass, both told the view's [`OutputBlit`].
pub struct FinalPassTarget<'a> {
    /// The finished main texture the pass reads.
    pub source: &'a TextureView,
    /// The target ([`OutputBlit::FinalPassWrites`]), or the other main texture, which the blit
    /// copies out.
    pub destination: RenderPassColorAttachment<'a>,
}

impl<'a> FinalPassTarget<'a> {
    /// The format the final pass renders in, which its pipeline is specialised on; `None` for a
    /// `Skip` view, which has no final pass.
    pub fn format(
        camera: &ExtractedCamera,
        blit: Option<&OutputBlit>,
        target: &ViewTarget,
    ) -> Option<TextureFormat> {
        match camera.output_mode {
            CameraOutputMode::Skip => None,
            CameraOutputMode::Write { .. } => Some(
                direct_format(blit, camera, target).unwrap_or_else(|| target.main_texture_format()),
            ),
        }
    }

    /// Resolve a view's final pass target, `None` as for [`Self::format`]. Call once per view per
    /// frame: it takes the target's first write, or the view's post-process write, which flips the
    /// main texture.
    pub fn resolve(
        camera: &'a ExtractedCamera,
        blit: Option<&OutputBlit>,
        target: &'a ViewTarget,
    ) -> Option<Self> {
        if matches!(camera.output_mode, CameraOutputMode::Skip) {
            return None;
        }
        if direct_format(blit, camera, target).is_some() {
            // Cleared, not loaded: the fullscreen triangle covers the target either way.
            return Some(Self {
                source: target.main_texture_view(),
                destination: target.out_texture_color_attachment(Some(LinearRgba::NONE))?,
            });
        }
        let post = target.post_process_write();
        Some(Self {
            source: post.source,
            destination: RenderPassColorAttachment {
                view: post.destination,
                depth_slice: None,
                resolve_target: None,
                ops: Operations::default(),
            },
        })
    }
}

/// The target's format when the final pass writes it itself.
fn direct_format(
    blit: Option<&OutputBlit>,
    camera: &ExtractedCamera,
    target: &ViewTarget,
) -> Option<TextureFormat> {
    writes_directly(
        blit,
        camera.viewport.is_some(),
        target.out_texture_view_format(),
    )
}

/// Only onto a whole target that encodes sRGB on write, as the final pass's linear output needs: the
/// blit places a viewport and encodes for any other.
fn writes_directly(
    blit: Option<&OutputBlit>,
    has_viewport: bool,
    format: Option<TextureFormat>,
) -> Option<TextureFormat> {
    let encodes_srgb = |format: &TextureFormat| format.remove_srgb_suffix() != *format;
    format.filter(|format| {
        blit == Some(&OutputBlit::FinalPassWrites) && !has_viewport && encodes_srgb(format)
    })
}

/// Whether a view is blitted: always without an [`OutputBlit`], and for a final pass that writes the
/// target only when nothing has written it this frame.
fn wants_blit(blit: Option<&OutputBlit>, target_written: bool) -> bool {
    match blit {
        None => true,
        Some(OutputBlit::FinalPassWrites) => !target_written,
        Some(OutputBlit::Unread) => false,
    }
}

fn view_wants_blit(view: ViewQuery<(&ViewTarget, Option<&OutputBlit>)>) -> bool {
    let (target, blit) = view.into_inner();
    wants_blit(blit, target.needs_present())
}

/// Puts [`wants_blit`] before bevy's blit, replaced in its seat in both view schedules.
pub(crate) struct FinalPassPlugin;

impl Plugin for FinalPassPlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins(ExtractComponentPlugin::<OutputBlit>::default());
        let Some(render_app) = app.get_sub_app_mut(RenderApp) else {
            return;
        };
        let only = ScheduleCleanupPolicy::RemoveSystemsOnly;
        render_app
            .remove_systems_in_set(Core2d, upscaling, only)
            .expect("Bevy's upscaling is in Core2d, built before this plugin");
        render_app
            .remove_systems_in_set(Core3d, upscaling, only)
            .expect("Bevy's upscaling is in Core3d, built before this plugin");
        render_app
            .add_systems(
                Core2d,
                upscaling
                    .run_if(view_wants_blit)
                    .after(Core2dSystems::PostProcess),
            )
            .add_systems(
                Core3d,
                upscaling
                    .run_if(view_wants_blit)
                    .after(Core3dSystems::PostProcess),
            );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_blit_runs_unless_the_target_is_written_or_unread() {
        assert!(wants_blit(None, false));
        assert!(wants_blit(None, true));
        assert!(!wants_blit(Some(&OutputBlit::FinalPassWrites), true));
        // The decode is still compiling: the frame is copied out undecoded, not left unwritten.
        assert!(wants_blit(Some(&OutputBlit::FinalPassWrites), false));
        assert!(!wants_blit(Some(&OutputBlit::Unread), false));
    }

    #[test]
    fn a_final_pass_writes_only_a_whole_srgb_target() {
        let srgb = Some(TextureFormat::Bgra8UnormSrgb);
        let direct = Some(&OutputBlit::FinalPassWrites);
        assert_eq!(writes_directly(direct, false, srgb), srgb);
        assert_eq!(writes_directly(direct, true, srgb), None);
        assert_eq!(
            writes_directly(direct, false, Some(TextureFormat::Bgra8Unorm)),
            None
        );
        assert_eq!(writes_directly(direct, false, None), None);
        assert_eq!(writes_directly(None, false, srgb), None);
        assert_eq!(
            writes_directly(Some(&OutputBlit::Unread), false, srgb),
            None
        );
    }
}
