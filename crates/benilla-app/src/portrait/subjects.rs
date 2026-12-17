//! The pfUI layer's subject portraits: a region bound to a creature display or a unit by GUID
//! (`benilla_ui::script::pfui_host::portrait_subjects`) shows that subject's face, baked once
//! in the [`SUBJECT_SLOT`] booth with the model's portrait camera and kept until the client
//! leaves the world. Subjects bake one at a time, in the order the interface first draws them; a
//! region waits transparent until its face lands.
//!
//! Follows ClassicAPI's `model/Portrait.cpp`.

use std::collections::HashMap;

use benilla_ui::script::pfui_host::portrait_subjects::PortraitSubject;
use bevy::prelude::*;

use super::panes::{sync_stand_in, PaneDisplays, StandIn};
use super::{BoothPanes, PortraitImages, PortraitSource};
use crate::entities::Creatures;

/// The subject booth's token. Upper case, so no `SetPortraitTexture` token, which is lowercased,
/// can name it.
pub(super) const SUBJECT_SLOT: &str = "SUBJECT";

/// Frames a subject may sit before it is given up and shows nothing.
/// Deviation: the DLL keeps stepping a display's load for as long as it waits; one booth bakes
/// every subject here, so a display whose model never loads would otherwise hold it for good.
const GIVE_UP_FRAMES: u32 = 600;

/// Every subject face baked, the subjects waiting, and the one in the booth.
#[derive(Resource, Default)]
pub(crate) struct SubjectBakes {
    /// `None` for a subject given up.
    faces: HashMap<PortraitSubject, Option<Handle<Image>>>,
    queue: Vec<PortraitSubject>,
    sitting: Option<Sitting>,
}

struct Sitting {
    subject: PortraitSubject,
    /// A display subject's stand-in, built from the display cache.
    stand_in: Option<StandIn>,
    frames: u32,
}

impl SubjectBakes {
    /// The entity the booth mirrors this frame: the sitting display's built stand-in, or the
    /// sitting unit, which `unit_of` finds by GUID.
    pub(super) fn seat(&self, unit_of: impl Fn(u64) -> Option<Entity>) -> Option<Entity> {
        let sitting = self.sitting.as_ref()?;
        match sitting.subject {
            PortraitSubject::Display(_) => sitting
                .stand_in
                .as_ref()
                .filter(|s| s.built)
                .map(|s| s.entity),
            PortraitSubject::Unit(guid) => unit_of(guid),
        }
    }

    /// File the booth's settled bake as the sitting subject's face; answers the stand-in to
    /// despawn.
    pub(super) fn file(&mut self, face: Handle<Image>) -> Option<Entity> {
        let sitting = self.sitting.take()?;
        self.faces.insert(sitting.subject, Some(face));
        sitting.stand_in.map(|s| s.entity)
    }
}

/// Queue each drawn subject without a face, bind each drawn one with a face, and seat the next
/// subject when the booth is free. Leaving the world drops every face, as ClassicAPI's
/// `ClearOnLogout` does with the engine's own caches.
#[allow(clippy::too_many_arguments)]
pub(super) fn feed_subjects(
    mut commands: Commands,
    mut bakes: ResMut<SubjectBakes>,
    marks: Res<BoothPanes>,
    mut portraits: ResMut<PortraitImages>,
    creatures: Option<Res<Creatures>>,
    mut displays: ResMut<PaneDisplays>,
    index: Res<crate::net::GuidIndex>,
    mut logged_out: MessageReader<crate::net::LoggedOutMessage>,
    mut disconnected: MessageReader<crate::net::DisconnectedMessage>,
) {
    let bakes = &mut *bakes;
    let left = logged_out.read().count() + disconnected.read().count() > 0;
    if left {
        if let Some(stand_in) = bakes.sitting.take().and_then(|s| s.stand_in) {
            commands.entity(stand_in.entity).despawn();
        }
        bakes.faces.clear();
        bakes.queue.clear();
        portraits
            .0
            .retain(|token, _| PortraitSubject::of_token(token).is_none());
    }
    for token in marks.0.keys() {
        let Some(subject) = PortraitSubject::of_token(token) else {
            continue;
        };
        match bakes.faces.get(&subject) {
            Some(face) => {
                let src = face
                    .clone()
                    .map_or(PortraitSource::Empty, PortraitSource::Live);
                if portraits.0.get(token) != Some(&src) {
                    portraits.0.insert(token.clone(), src);
                }
            }
            None => {
                let sitting = bakes.sitting.as_ref().map(|s| s.subject);
                if sitting != Some(subject) && !bakes.queue.contains(&subject) {
                    bakes.queue.push(subject);
                }
            }
        }
    }
    // A unit the client does not hold waits in the queue until it is seen.
    if bakes.sitting.is_none() {
        let next = bakes.queue.iter().position(|s| match s {
            PortraitSubject::Display(_) => true,
            PortraitSubject::Unit(guid) => index.0.contains_key(guid),
        });
        if let Some(i) = next {
            bakes.sitting = Some(Sitting {
                subject: bakes.queue.remove(i),
                stand_in: None,
                frames: 0,
            });
        }
    }
    let mut give_up = false;
    let want = bakes.sitting.as_ref().and_then(|s| match s.subject {
        PortraitSubject::Display(d) => Some(d),
        PortraitSubject::Unit(_) => None,
    });
    if let Some(sitting) = bakes.sitting.as_mut() {
        sync_stand_in(
            &mut commands,
            &mut sitting.stand_in,
            want,
            creatures.as_deref(),
        );
        sitting.frames += 1;
        give_up = sitting.frames > GIVE_UP_FRAMES;
    }
    if give_up {
        if let Some(sitting) = bakes.sitting.take() {
            debug!("portrait: subject {:?} never baked", sitting.subject);
            bakes.faces.insert(sitting.subject, None);
            if let Some(stand_in) = sitting.stand_in {
                commands.entity(stand_in.entity).despawn();
            }
        }
    }
    let wanted: Vec<u32> = want.into_iter().collect();
    if displays.portraits != wanted {
        displays.portraits = wanted;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_filed_face_frees_the_booth_and_hands_back_the_stand_in() {
        let mut bakes = SubjectBakes::default();
        let stand_in = Entity::from_raw_u32(7).unwrap();
        bakes.sitting = Some(Sitting {
            subject: PortraitSubject::Display(1234),
            stand_in: Some(StandIn {
                display: 1234,
                entity: stand_in,
                built: true,
            }),
            frames: 3,
        });
        assert_eq!(bakes.seat(|_| None), Some(stand_in));
        assert_eq!(bakes.file(Handle::default()), Some(stand_in));
        assert!(bakes.sitting.is_none());
        assert!(matches!(
            bakes.faces.get(&PortraitSubject::Display(1234)),
            Some(Some(_))
        ));
        assert_eq!(bakes.seat(|_| None), None);
    }

    #[test]
    fn a_unit_subject_sits_on_the_unit_its_guid_finds() {
        let mut bakes = SubjectBakes::default();
        let unit = Entity::from_raw_u32(9).unwrap();
        bakes.sitting = Some(Sitting {
            subject: PortraitSubject::Unit(42),
            stand_in: None,
            frames: 0,
        });
        assert_eq!(bakes.seat(|g| (g == 42).then_some(unit)), Some(unit));
        assert_eq!(bakes.seat(|_| None), None);
    }
}
