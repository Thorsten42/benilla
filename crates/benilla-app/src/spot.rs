//! tortoise: where a picture was taken. One line tells the camera's view: the map, the eye, its
//! bearing clockwise from north, its pitch (up is positive), the minute the light is drawn at and
//! the zone, which is all a still of the same view needs. The debug panel copies it, and a
//! screenshot carries it in its file as the PNG's `Comment`, which a picture viewer lists among the
//! properties; the picture itself is the same.

use benilla_assets::coords::bevy_to_wow;
use bevy::ecs::system::SystemParam;
use bevy::prelude::*;

/// What the line is made of.
#[derive(SystemParam)]
pub(crate) struct Spot<'w, 's> {
    map: Option<Res<'w, benilla_world::world_map::CurrentMap>>,
    zone: Option<Res<'w, crate::area::CommittedZone>>,
    areas: Option<Res<'w, crate::area::AreaTableRes>>,
    clock: Option<Res<'w, benilla_world::lighting::GameClock>>,
    camera: Query<'w, 's, &'static Transform, With<benilla_world::view::WorldCamera>>,
}

impl Spot<'_, '_> {
    /// The line of what the world's camera sees; nothing outside the world.
    pub(crate) fn line(&self) -> Option<String> {
        let camera = self.camera.single().ok()?;
        let (map, clock) = self.map.as_ref().zip(self.clock.as_ref())?;
        let zone = (self.zone.as_ref().and_then(|z| z.0))
            .zip(self.areas.as_ref())
            .and_then(|(zone, a)| a.0.name(zone))
            .unwrap_or("?");
        Some(line(map.0, camera, clock.minute, zone))
    }
}

/// The line of a camera's view.
pub(crate) fn line(map: u32, camera: &Transform, minute: u32, zone: &str) -> String {
    let [x, y, z] = bevy_to_wow(camera.translation);
    let [fx, fy, fz] = bevy_to_wow(camera.forward().as_vec3());
    let bearing = (-fy.atan2(fx).to_degrees()).rem_euclid(360.0);
    let pitch = fz.clamp(-1.0, 1.0).asin().to_degrees();
    format!(
        "spot map={map} x={x:.1} y={y:.1} z={z:.1} bearing={bearing:.1} pitch={pitch:.1} \
         time={:02}:{:02} eye=camera zone={zone}",
        minute / 60 % 24,
        minute % 60
    )
}

/// `picture` as the bytes of a PNG, with `note` in it if there is one.
pub(crate) fn png(picture: &image::RgbImage, note: Option<&str>) -> std::io::Result<Vec<u8>> {
    let mut file = std::io::Cursor::new(Vec::new());
    picture
        .write_to(&mut file, image::ImageFormat::Png)
        .map_err(std::io::Error::other)?;
    let mut file = file.into_inner();
    if let Some(note) = note {
        put_note(&mut file, note);
    }
    Ok(file)
}

/// A PNG's signature and its `IHDR` chunk, whose data are 13 bytes.
const HEADER: usize = 8 + 4 + 4 + 13 + 4;

/// Puts `note` into a PNG as its `Comment`: a `tEXt` chunk right behind the header.
fn put_note(file: &mut Vec<u8>, note: &str) {
    if file.get(12..16) != Some(b"IHDR") || file.len() < HEADER {
        return;
    }
    let mut body = b"tEXtComment\0".to_vec();
    // The chunk holds Latin-1.
    body.extend(note.chars().map(|c| u8::try_from(c).unwrap_or(b'?')));
    // The length counts the data alone, the checksum the chunk's name as well.
    let mut chunk = (body.len() as u32 - 4).to_be_bytes().to_vec();
    chunk.extend(&body);
    chunk.extend(crc32(&body).to_be_bytes());
    file.splice(HEADER..HEADER, chunk);
}

/// The checksum of a PNG's chunks (CRC-32, ISO 3309).
fn crc32(bytes: &[u8]) -> u32 {
    !bytes.iter().fold(!0, |crc, byte| {
        (0..8).fold(crc ^ u32::from(*byte), |c, _| {
            (c >> 1) ^ if c & 1 == 1 { 0xedb8_8320 } else { 0 }
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use benilla_assets::coords::wow_to_bevy;

    /// North is bearing 0, east 90 (the world's -y), and looking up is a positive pitch.
    #[test]
    fn a_spot_line_tells_the_cameras_view() {
        let eye = wow_to_bevy([-4467.8, -1688.3, 529.5]);
        let of = |to: [f32; 3]| {
            let camera = Transform::from_translation(eye).looking_to(wow_to_bevy(to), Vec3::Y);
            line(0, &camera, 1185, "Dun Morogh")
        };
        let up = of([0.0, -1.0, 1.0]);
        assert!(up.starts_with("spot map=0 x=-4467.8 y=-1688.3 z=529.5 bearing=90.0 pitch=45.0 "));
        assert!(up.ends_with(" time=19:45 eye=camera zone=Dun Morogh"));
        assert!(of([-1.0, 0.0, 0.0]).contains("bearing=180.0 "));
    }

    /// The note is a chunk of its own with the format's checksum, and the picture stays the same.
    #[test]
    fn a_screenshot_carries_its_spot() {
        // The checksum every PNG ends with.
        assert_eq!(crc32(b"IEND"), 0xae42_6082);
        let picture = image::RgbImage::from_fn(5, 3, |x, y| image::Rgb([x as u8, y as u8, 7]));
        let plain = png(&picture, None).unwrap();
        let noted = png(&picture, Some("spot map=0 zone=\u{c9}")).unwrap();
        assert_eq!(image::load_from_memory(&noted).unwrap().to_rgb8(), picture);
        let chunk = b"\0\0\0\x19tEXtComment\0spot map=0 zone=\xc9";
        assert_eq!(noted[HEADER..][..chunk.len()], *chunk);
        assert_eq!(noted.len(), plain.len() + chunk.len() + 4);
        assert_eq!(noted[HEADER + chunk.len() + 4..], plain[HEADER..]);
    }
}
