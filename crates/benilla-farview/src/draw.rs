//! A small software rasteriser, so far data can be looked at without the game: perspective
//! triangles into a colour and a depth buffer, each pixel coloured by the caller.

/// A vertex in raw WoW coordinates with its texture coordinates.
#[derive(Debug, Clone, Copy)]
pub struct Vertex {
    pub at: [f32; 3],
    pub uv: [f32; 2],
}

/// What a pixel's colour is computed from.
#[derive(Debug, Clone, Copy)]
pub struct Fragment {
    pub uv: [f32; 2],
    /// Planar eye depth, yards.
    pub depth: f32,
    /// The yards one pixel covers at that depth.
    pub footprint: f32,
}

/// A camera: the eye and its axes in raw WoW coordinates.
#[derive(Debug, Clone, Copy)]
pub struct Camera {
    pub eye: [f32; 3],
    right: [f32; 3],
    up: [f32; 3],
    forward: [f32; 3],
}

impl Camera {
    /// `bearing` in degrees clockwise from north, `pitch` in degrees above level.
    pub fn new(eye: [f32; 3], bearing: f32, pitch: f32) -> Self {
        let (sb, cb) = bearing.to_radians().sin_cos();
        let (sp, cp) = pitch.to_radians().sin_cos();
        // East is -y.
        Self {
            eye,
            right: [-sb, -cb, 0.0],
            up: [-cb * sp, sb * sp, cp],
            forward: [cb * cp, -sb * cp, sp],
        }
    }

    /// A point as right, up and forward yards from the eye.
    fn view(&self, p: [f32; 3]) -> [f32; 3] {
        let d = [0, 1, 2].map(|i| p[i] - self.eye[i]);
        [self.right, self.up, self.forward].map(|a| a[0] * d[0] + a[1] * d[1] + a[2] * d[2])
    }
}

/// The picture under construction, gamma-space RGB in 0..1.
pub struct Canvas {
    pub width: usize,
    pub height: usize,
    /// Pixels per unit of tangent.
    pub focal: f32,
    pub rgb: Vec<[f32; 3]>,
    /// Planar eye depth, infinite where nothing was drawn.
    pub depth: Vec<f32>,
}

/// The nearest depth drawn, yards.
const NEAR: f32 = 1.0;

/// A clipped vertex: view position and texture coordinates.
type Clip = ([f32; 3], [f32; 2]);

impl Canvas {
    /// `fov` is the horizontal field of view in degrees.
    pub fn new(width: usize, height: usize, fov: f32, sky: [f32; 3]) -> Self {
        Self {
            width,
            height,
            focal: width as f32 / 2.0 / (fov.to_radians() / 2.0).tan(),
            rgb: vec![sky; width * height],
            depth: vec![f32::INFINITY; width * height],
        }
    }

    /// Draws a triangle list, both sides.
    pub fn draw(
        &mut self,
        camera: &Camera,
        vertices: &[Vertex],
        indices: &[u32],
        shade: &dyn Fn(Fragment) -> [f32; 3],
    ) {
        for t in indices.as_chunks::<3>().0 {
            let corner = [0, 1, 2].map(|k| {
                let v = &vertices[t[k] as usize];
                (camera.view(v.at), v.uv)
            });
            // Clip against the near plane: up to four corners remain.
            let mut kept: Vec<Clip> = Vec::with_capacity(4);
            for k in 0..3 {
                let (a, b) = (corner[k], corner[(k + 1) % 3]);
                let (inside, next) = (a.0[2] >= NEAR, b.0[2] >= NEAR);
                if inside {
                    kept.push(a);
                }
                if inside != next {
                    let s = (NEAR - a.0[2]) / (b.0[2] - a.0[2]);
                    kept.push((
                        [0, 1, 2].map(|i| a.0[i] + s * (b.0[i] - a.0[i])),
                        [0, 1].map(|i| a.1[i] + s * (b.1[i] - a.1[i])),
                    ));
                }
            }
            for k in 2..kept.len() {
                self.fill([kept[0], kept[k - 1], kept[k]], shade);
            }
        }
    }

    fn fill(&mut self, tri: [Clip; 3], shade: &dyn Fn(Fragment) -> [f32; 3]) {
        let (w, h) = (self.width as f32, self.height as f32);
        let p = tri.map(|(v, _)| {
            [
                w / 2.0 + self.focal * v[0] / v[2],
                h / 2.0 - self.focal * v[1] / v[2],
            ]
        });
        let edge = |a: [f32; 2], b: [f32; 2], c: [f32; 2]| {
            (c[0] - a[0]) * (b[1] - a[1]) - (c[1] - a[1]) * (b[0] - a[0])
        };
        let area = edge(p[0], p[1], p[2]);
        if area == 0.0 {
            return;
        }
        let bounds = |i: usize, size: f32| {
            let (lo, hi) = p.iter().fold((f32::MAX, f32::MIN), |(lo, hi), q| {
                (lo.min(q[i]), hi.max(q[i]))
            });
            (hi >= 0.0 && lo < size).then(|| (lo.max(0.0) as usize, hi.min(size - 1.0) as usize))
        };
        let (Some((x0, x1)), Some((y0, y1))) = (bounds(0, w), bounds(1, h)) else {
            return;
        };
        for y in y0..=y1 {
            for x in x0..=x1 {
                let c = [x as f32 + 0.5, y as f32 + 0.5];
                let b = [
                    edge(p[1], p[2], c) / area,
                    edge(p[2], p[0], c) / area,
                    edge(p[0], p[1], c) / area,
                ];
                if b.iter().any(|&v| v < 0.0) {
                    continue;
                }
                let depth = 1.0 / (0..3).map(|k| b[k] / tri[k].0[2]).sum::<f32>();
                let at = y * self.width + x;
                if depth >= self.depth[at] {
                    continue;
                }
                let uv = [0, 1].map(|i| {
                    (0..3)
                        .map(|k| b[k] * tri[k].1[i] / tri[k].0[2])
                        .sum::<f32>()
                });
                self.depth[at] = depth;
                self.rgb[at] = shade(Fragment {
                    uv: uv.map(|v| v * depth),
                    depth,
                    footprint: depth / self.focal,
                });
            }
        }
    }

    /// The picture as 8-bit RGB rows, top first.
    pub fn bytes(&self) -> Vec<u8> {
        self.rgb
            .iter()
            .flat_map(|c| c.map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8))
            .collect()
    }
}

/// A picture's colour at `uv`, bilinear on the level whose pixels are about `footprint` yards for a
/// picture `extent` yards wide, clamped at the edges; channels in 0..1.
pub fn sample(pic: &crate::Picture, uv: [f32; 2], footprint: f32, extent: f32) -> [f32; 4] {
    let texel = extent / pic.size as f32;
    let level = ((footprint / texel).max(1.0).log2().round() as usize).min(pic.levels.len() - 1);
    let edge = (pic.size >> level).max(1);
    let px = &pic.levels[level];
    let last = edge as f32 - 1.0;
    let [x, y] = uv.map(|v| (v * edge as f32 - 0.5).clamp(0.0, last));
    let (x0, y0) = (x as usize, y as usize);
    let (x1, y1) = ((x0 + 1).min(edge - 1), (y0 + 1).min(edge - 1));
    let (fx, fy) = (x - x0 as f32, y - y0 as f32);
    [0, 1, 2, 3].map(|ch| {
        let t = |x: usize, y: usize| f32::from(px[(y * edge + x) * 4 + ch]);
        let top = t(x0, y0) * (1.0 - fx) + t(x1, y0) * fx;
        let bottom = t(x0, y1) * (1.0 - fx) + t(x1, y1) * fx;
        (top * (1.0 - fy) + bottom * fy) / 255.0
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A square 100 yd north covers the middle; one behind it is hidden, one to the east is right.
    #[test]
    fn the_nearer_surface_wins_and_east_is_right() {
        let camera = Camera::new([0.0, 0.0, 0.0], 0.0, 0.0);
        let mut canvas = Canvas::new(64, 64, 90.0, [0.0; 3]);
        let square = |north: f32, west: f32, half: f32| {
            [(1.0, -1.0), (1.0, 1.0), (-1.0, 1.0), (-1.0, -1.0)].map(|(y, z)| Vertex {
                at: [north, west + y * half, z * half],
                uv: [0.0; 2],
            })
        };
        let quad = [0, 1, 2, 0, 2, 3];
        canvas.draw(&camera, &square(100.0, 0.0, 20.0), &quad, &|_| {
            [1.0, 0.0, 0.0]
        });
        canvas.draw(&camera, &square(200.0, 0.0, 20.0), &quad, &|_| {
            [0.0, 1.0, 0.0]
        });
        canvas.draw(&camera, &square(100.0, -80.0, 10.0), &quad, &|_| {
            [0.0, 0.0, 1.0]
        });
        let at = |x: usize, y: usize| canvas.rgb[y * 64 + x];
        assert_eq!(at(32, 32), [1.0, 0.0, 0.0]);
        assert_eq!(at(32 + 25, 32), [0.0, 0.0, 1.0]);
        assert_eq!(at(32 - 25, 32), [0.0; 3]);
        assert!((canvas.depth[32 * 64 + 32] - 100.0).abs() < 0.01);
    }
}
