//! The power / session wheel: Mass Effect 1's conversation (dialogue) reply wheel (movie GUI_SF_Conversation, survey
//! 2026-11-21: scratch/me-ui-extract/survey/Conversation/wheel-shapes.md) living in the bar's black gap. At rest it is the
//! wheel with nothing on it (all six wedges Off, no arms, no text) and a small "Power and session" label under it; the
//! pointer over it (or a tap) opens level 1 at once (no animation, like the game): Session on the left, Power on the right.
//! Choosing one swaps the same wheel to that group (level 2); choosing an action runs it, Back returns to level 1.
//!
//! The paths below are the movie's shapes in STAGE px relative to the hub (the pointer's ellipse centre, stage
//! (641.1, 634.2)), y down, already placed per slot (wheel_paths.out); the fills are its gradient records. `layout.rs`
//! places the wheel (`Place`: the hub on the sheet and the sheet px per stage px), this module picks the slot under the
//! pointer, moves the selection with the keys and draws it.

use std::time::{Duration, Instant};

use gtk::cairo::{Context, Extend, FillRule, LinearGradient, LineCap, LineJoin, Matrix, RadialGradient};
use normandy_common::draw::{self, Align, Rgb};

use crate::layout::{Action, Rect};
use crate::search::Nav;

// --- the movie's shapes (stage px, hub-relative) -------------------------------------------------------------------------
/// Shape 5: the black base, an even-odd annulus (outer ellipse minus the hole the pointer travels in).
const RING: &str = "M35.34 4.12 Q34.48 -4.65 23.96 -10.59 Q13.79 -16.33 -0.02 -16.33 Q-13.87 -16.33 -24.04 -10.59 Q-34.56 -4.65 -35.42 4.11 Q-36.31 13.30 -26.16 20.11 Q-15.64 27.15 -0.02 27.16 Q15.54 27.15 26.08 20.11 Q36.23 13.32 35.34 4.12 M36.69 -16.54 Q52.77 -7.46 54.09 5.95 Q55.46 20.01 39.93 30.41 Q23.81 41.19 -0.02 41.20 Q-23.89 41.19 -39.99 30.41 Q-55.53 20.01 -54.15 5.94 Q-52.83 -7.46 -36.73 -16.54 Q-21.18 -25.32 -0.02 -25.31 Q21.12 -25.32 36.69 -16.54";
/// The ring's bounds (x0, y0, x1, y1): 111 x 66.5 stage px, centred about 8 px below the hub (the wheel is tilted).
pub const RING_BOUNDS: (f64, f64, f64, f64) = (-55.53, -25.32, 55.46, 41.20);
/// Shape 7: the six black radial gaps between the wedges and their outline.
const DIVIDERS: &str = "M-35.86 5.34 L-35.65 5.82 Q-34.51 8.30 -32.10 10.77 L-32.10 10.75 L-31.92 10.93 Q-21.75 20.96 -1.16 21.37 L-0.18 21.40 L-0.38 32.30 L-0.48 32.30 L-0.52 34.09 L-1.50 34.06 Q-10.30 33.90 -17.58 32.41 L-17.99 32.41 L-18.07 32.39 Q-28.44 30.17 -35.75 25.29 Q-35.29 25.08 -34.92 24.67 Q-27.84 29.32 -17.88 31.43 L-17.47 31.43 Q-10.23 32.92 -1.48 33.08 L-1.44 31.32 L-1.34 31.32 L-1.18 22.34 Q-22.23 21.92 -32.61 11.62 L-32.79 11.44 Q-35.35 8.85 -36.53 6.21 L-47.31 9.55 L-47.06 10.34 Q-46.00 13.66 -43.39 16.98 L-43.23 17.18 Q-40.21 20.91 -36.22 23.78 L-37.00 24.42 Q-40.99 21.53 -43.99 17.80 L-44.13 17.60 L-44.15 17.60 L-44.15 17.59 Q-46.88 14.13 -47.98 10.65 L-47.98 10.66 L-48.25 9.81 L-48.50 8.89 L-48.44 8.87 L-48.52 8.55 L-48.66 7.70 L-48.66 7.74 L-48.78 6.76 L-48.78 6.74 Q-49.03 3.60 -48.00 0.49 L-47.10 0.76 L-47.06 0.78 Q-48.04 3.71 -47.81 6.67 L-47.70 7.59 L-47.57 8.32 L-36.96 5.11 Q-38.81 -0.22 -35.31 -5.68 Q-32.38 -10.35 -26.47 -13.56 L-31.51 -15.11 Q-39.11 -11.33 -43.46 -5.68 Q-45.44 -3.16 -46.53 -0.63 L-46.88 -0.63 L-47.59 -0.61 Q-46.46 -3.45 -44.22 -6.27 L-44.22 -6.29 Q-40.07 -11.68 -33.04 -15.41 L-33.14 -15.45 L-30.84 -16.51 Q-27.82 -17.97 -24.22 -19.16 L-23.83 -19.30 L-23.90 -19.28 L-21.71 -19.97 L-20.86 -19.19 L-23.59 -18.36 L-23.68 -18.30 Q-27.36 -17.10 -30.43 -15.64 L-25.42 -14.13 Q-23.01 -15.36 -20.06 -16.40 L-19.96 -16.42 Q-10.99 -19.65 -0.41 -19.72 L-0.36 -22.01 Q-10.18 -21.96 -18.96 -19.71 L-20.19 -20.40 Q-10.85 -22.92 -0.36 -22.99 L-0.13 -22.99 L0.65 -23.01 L0.65 -22.99 L0.85 -22.99 Q11.67 -22.95 21.31 -20.27 Q20.46 -19.85 20.25 -19.56 Q11.09 -21.98 0.85 -22.01 L0.86 -19.72 Q11.44 -19.69 20.43 -16.53 L20.80 -16.40 Q23.73 -15.38 26.18 -14.12 L31.20 -15.64 Q28.08 -17.10 24.40 -18.30 L24.06 -18.43 L21.74 -19.14 L22.13 -19.32 Q22.72 -19.56 23.02 -19.78 L24.37 -19.35 L24.70 -19.23 Q28.43 -18.00 31.61 -16.53 L33.95 -15.45 L33.81 -15.41 Q40.80 -11.68 44.99 -6.27 L44.99 -6.29 Q47.16 -3.50 48.29 -0.68 L47.21 -0.71 Q46.14 -3.22 44.21 -5.68 Q39.83 -11.33 32.28 -15.11 L27.24 -13.56 Q33.08 -10.35 36.05 -5.68 Q39.52 -0.22 37.71 5.11 L48.33 8.30 L48.42 7.72 L48.52 6.67 Q48.75 3.51 47.65 0.39 L48.68 0.39 Q49.75 3.55 49.50 6.74 L49.39 7.86 L49.39 7.88 L49.38 7.89 L49.30 8.43 L49.16 9.58 L49.06 9.55 L48.99 9.76 L48.75 10.63 L48.75 10.65 L48.74 10.65 Q47.58 14.20 44.80 17.69 L44.78 17.71 L44.71 17.80 Q41.67 21.56 37.68 24.47 L37.16 23.96 L36.99 23.75 Q40.94 20.89 43.94 17.18 L44.03 17.09 Q46.70 13.73 47.81 10.34 L48.04 9.51 L37.29 6.21 Q36.03 8.89 33.44 11.52 L33.35 11.62 Q28.06 16.86 20.18 19.52 Q12.26 22.20 1.57 22.34 L1.68 31.43 L1.77 31.43 L1.79 33.08 L6.12 32.94 L7.89 32.83 L14.27 32.16 L17.83 31.56 L18.42 31.43 L18.85 31.43 Q28.43 29.41 35.67 24.65 L35.76 24.69 L36.68 25.17 Q29.19 30.22 19.06 32.39 L18.95 32.41 L18.51 32.41 L18.08 32.51 L18.05 32.51 L18.03 32.51 L14.41 33.14 L7.96 33.81 L6.15 33.92 L1.81 34.06 L0.83 34.08 L0.81 32.41 L0.72 32.41 L0.60 21.40 L1.57 21.37 Q11.99 21.23 19.72 18.63 Q27.42 16.06 32.60 11.00 L32.74 10.82 L32.74 10.84 Q35.19 8.34 36.40 5.80 L36.65 5.32 L36.79 4.81 Q38.42 -0.11 35.23 -5.15 Q32.37 -9.62 26.78 -12.71 L26.12 -13.07 L26.09 -13.07 L25.73 -13.25 Q23.34 -14.47 20.48 -15.48 L20.39 -15.52 L20.23 -15.57 L20.16 -15.59 L20.11 -15.61 Q11.27 -18.71 0.86 -18.75 L-0.40 -18.75 Q-10.81 -18.68 -19.62 -15.50 L-20.04 -15.36 L-20.06 -15.36 Q-22.74 -14.40 -24.98 -13.26 L-25.99 -12.70 Q-31.67 -9.62 -34.48 -5.17 L-34.48 -5.15 Q-37.71 -0.11 -36.04 4.79 L-35.86 5.34";
/// The six wedges (ring segments), slot 0..5, in their "Off" geometry (the same for every state; only the fill changes).
/// Slots 0 / 1 / 5 are the mirror of 3 / 2 / 4, but the mirror axis is not exactly x = 0, so all six are kept.
const WEDGE: [&str; 6] = [
    "M48.19 6.67 L48.08 7.59 L47.96 8.32 L37.34 5.11 Q39.19 -0.22 35.69 -5.68 Q32.76 -10.35 26.85 -13.56 L31.89 -15.11 Q39.49 -11.33 43.84 -5.68 Q45.83 -3.16 46.91 -0.63 L47.44 0.78 Q48.42 3.71 48.19 6.67",
    "M47.69 9.55 L47.44 10.34 Q46.38 13.66 43.77 16.98 L43.61 17.18 Q40.59 20.91 36.60 23.78 L35.30 24.67 Q28.22 29.32 18.26 31.43 L17.85 31.43 Q10.61 32.92 1.86 33.08 L1.82 31.32 L1.72 31.32 L1.56 22.34 Q22.61 21.92 32.99 11.62 L33.17 11.44 Q35.73 8.85 36.91 6.21 L47.69 9.55",
    "M-47.31 9.55 L-47.06 10.34 Q-46.00 13.66 -43.39 16.98 L-43.23 17.18 Q-40.21 20.91 -36.22 23.78 L-34.92 24.67 Q-27.84 29.32 -17.88 31.43 L-17.47 31.43 Q-10.23 32.92 -1.48 33.08 L-1.44 31.32 L-1.34 31.32 L-1.18 22.34 Q-22.23 21.92 -32.61 11.62 L-32.79 11.44 Q-35.35 8.85 -36.53 6.21 L-47.31 9.55",
    "M-47.81 6.67 L-47.70 7.59 L-47.58 8.32 L-36.96 5.11 Q-38.81 -0.22 -35.31 -5.68 Q-32.38 -10.35 -26.47 -13.56 L-31.51 -15.11 Q-39.11 -11.33 -43.46 -5.68 Q-45.45 -3.16 -46.53 -0.63 L-47.06 0.78 Q-48.04 3.71 -47.81 6.67",
    "M-30.43 -15.64 L-25.42 -14.13 Q-23.01 -15.36 -20.06 -16.40 L-19.96 -16.42 Q-14.01 -18.57 -7.35 -19.32 L-6.09 -19.44 L-0.41 -19.72 L-0.41 -19.83 L-0.36 -22.01 L-0.47 -22.01 L-6.09 -21.78 L-7.35 -21.68 Q-13.37 -21.14 -18.96 -19.71 L-20.86 -19.19 L-23.59 -18.36 L-23.68 -18.30 Q-27.36 -17.10 -30.43 -15.64",
    "M30.81 -15.64 L25.80 -14.13 Q23.39 -15.36 20.44 -16.40 L20.34 -16.42 Q14.39 -18.57 7.73 -19.32 L6.47 -19.44 L0.79 -19.72 L0.79 -19.83 L0.74 -22.01 L0.85 -22.01 L6.47 -21.78 L7.73 -21.68 Q13.75 -21.14 19.34 -19.71 L21.24 -19.19 L23.98 -18.36 L24.06 -18.30 Q27.74 -17.10 30.81 -15.64",
];
/// The arms (leader lines from a wedge out to its text row), slot 0..5: 3 px rounded bars, the upper / lower ones with a
/// 45 degree elbow. Drawn only for a slot that has a reply (the game hides the Arm of a slot without text).
const ARM: [&str; 6] = [
    "M91.23 -0.22 Q91.23 0.39 90.79 0.83 Q90.36 1.26 89.76 1.26 L47.94 1.31 L47.39 1.27 L46.18 -1.58 L46.36 -1.65 L47.71 -1.64 L89.76 -1.67 Q90.36 -1.69 90.79 -1.23 Q91.23 -0.80 91.23 -0.22",
    "M84.43 34.77 Q84.45 35.37 83.99 35.82 Q83.54 36.28 82.92 36.28 L51.47 36.28 L50.85 36.17 L50.62 36.05 L34.39 25.09 Q34.11 24.90 33.99 24.60 Q33.88 24.28 33.99 23.96 L34.36 23.43 L34.84 23.00 L34.89 22.96 L35.00 22.86 Q35.25 22.59 35.58 22.56 Q35.96 22.52 36.24 22.73 L51.93 33.26 L82.92 33.26 Q83.54 33.24 83.99 33.70 Q84.45 34.15 84.43 34.77",
    "M-84.05 34.77 Q-84.07 35.37 -83.61 35.82 Q-83.16 36.28 -82.54 36.28 L-51.09 36.28 L-50.47 36.17 L-50.24 36.05 L-34.01 25.09 Q-33.73 24.90 -33.61 24.60 Q-33.50 24.28 -33.61 23.96 L-33.98 23.43 L-34.46 23.00 L-34.51 22.96 L-34.62 22.86 Q-34.87 22.59 -35.20 22.56 Q-35.58 22.52 -35.86 22.73 L-51.55 33.26 L-82.54 33.26 Q-83.16 33.24 -83.61 33.70 Q-84.07 34.15 -84.05 34.77",
    "M-90.85 -0.22 Q-90.85 0.39 -90.41 0.83 Q-89.98 1.26 -89.38 1.26 L-47.56 1.31 L-47.01 1.27 L-45.80 -1.58 L-45.98 -1.65 L-47.33 -1.64 L-89.38 -1.67 Q-89.98 -1.69 -90.41 -1.23 Q-90.85 -0.80 -90.85 -0.22",
    "M-75.03 -27.43 Q-75.05 -26.82 -74.59 -26.36 Q-74.15 -25.92 -73.53 -25.92 L-35.43 -25.92 L-21.61 -18.89 L-17.38 -19.90 Q-17.42 -19.99 -17.44 -20.08 L-18.23 -20.58 L-34.39 -28.78 L-34.51 -28.83 L-35.10 -28.94 L-73.53 -28.94 Q-74.15 -28.94 -74.59 -28.47 Q-75.05 -28.03 -75.03 -27.43",
    "M75.41 -27.43 Q75.43 -26.82 74.97 -26.36 Q74.53 -25.92 73.91 -25.92 L35.81 -25.92 L21.99 -18.89 L17.76 -19.90 Q17.80 -19.99 17.82 -20.08 L18.61 -20.58 L34.77 -28.78 L34.89 -28.83 L35.48 -28.94 L73.91 -28.94 Q74.53 -28.94 74.97 -28.47 Q75.43 -28.03 75.41 -27.43",
];
/// The arms' bounds (x0, y0, x1, y1), slot 0..5.
pub const ARM_BOUNDS: [(f64, f64, f64, f64); 6] = [
    (46.18, -1.69, 91.23, 1.31),
    (33.88, 22.52, 84.45, 36.28),
    (-84.07, 22.52, -33.50, 36.28),
    (-90.85, -1.69, -45.80, 1.31),
    (-75.05, -28.94, -17.38, -18.89),
    (17.76, -28.94, 75.43, -18.89),
];
/// The arm's black outline (sprite 13, shape 12 x 2.87: about 9 stage px across a 3 px bar): the bar stroked this wide.
const ARM_HALO: f64 = 6.5;
/// Shape 1, the amber pointer (a chevron, in its own shape px): the solid outline and the half-transparent inside.
const POINTER: &str = "M25.35 -24.65 L0.05 34.75 0.0 34.65 0.0 34.75 -25.3 -24.65 -15.3 -24.65 -5.85 9.1 Q-4.7 12.3 0.0 13.4 4.7 12.3 5.9 9.1 L15.3 -24.65 25.35 -24.65";
const POINTER_IN: &str = "M5.4 5.4 Q4.35 8.6 0.0 9.7 -4.35 8.6 -5.4 5.4 L-13.6 -26.7 13.65 -26.7 5.4 5.4";
/// Shape 2, the hub ring shown when nothing is aimed at (angle "360"): the ring, its hole (half-transparent) and the
/// hole's 1 px white a0.2 outline.
const HUB: &str = "M22.7 -1.65 Q22.7 7.2 15.95 13.4 9.2 19.6 -0.5 19.6 -10.15 19.6 -16.9 13.4 -23.65 7.2 -23.65 -1.65 -23.65 -10.55 -16.9 -16.75 -10.15 -23.0 -0.5 -23.0 9.2 -23.0 15.95 -16.75 22.7 -10.55 22.7 -1.65 M13.05 -1.65 Q13.05 -6.85 9.1 -10.5 5.15 -14.15 -0.5 -14.1 -6.15 -14.15 -10.05 -10.5 -14.0 -6.85 -14.0 -1.65 -14.0 3.5 -10.05 7.15 -6.15 10.75 -0.5 10.75 5.15 10.75 9.1 7.15 13.05 3.5 13.05 -1.65";
const HUB_HOLE: &str = "M13.05 -1.65 Q13.05 3.5 9.1 7.15 5.15 10.75 -0.5 10.75 -6.15 10.75 -10.05 7.15 -14.0 3.5 -14.0 -1.65 -14.0 -6.85 -10.05 -10.5 -6.15 -14.15 -0.5 -14.1 5.15 -14.15 9.1 -10.5 13.05 -6.85 13.05 -1.65 Z";
const AMBER: u32 = 0xecab13;
/// The Arrow sprite's matrix (a, b, c, d, tx, ty: shape px -> stage px, the translation hub-relative) every 15 degrees
/// (frame = degrees + 1 of sprite 4, composed with its parent's scale .355); in between it is interpolated. The pointer
/// rides the ellipse 21.7 x 10.6 and is foreshortened by the wheel's tilt, so the matrices are skewed, not plain rotations.
const POINTER_M: [[f64; 6]; 24] = [
    [-0.1408, -0.1844, 0.2878, -0.0655, 20.54, -3.21],
    [-0.1610, -0.1549, 0.2410, -0.1152, 17.88, -5.75],
    [-0.1757, -0.1245, 0.1879, -0.1485, 14.66, -7.56],
    [-0.1854, -0.0926, 0.1330, -0.1650, 11.18, -8.89],
    [-0.1896, -0.0609, 0.0811, -0.1656, 7.55, -9.79],
    [-0.1887, -0.0301, 0.0367, -0.1525, 3.82, -10.36],
    [-0.1830, -0.0017, 0.0018, -0.1294, 0.06, -10.59],
    [-0.1845, 0.0294, -0.0341, -0.1535, -3.73, -10.36],
    [-0.1804, 0.0615, -0.0806, -0.1666, -7.45, -9.83],
    [-0.1708, 0.0931, -0.1343, -0.1653, -11.07, -8.94],
    [-0.1555, 0.1231, -0.1909, -0.1470, -14.59, -7.63],
    [-0.1349, 0.1506, -0.2451, -0.1106, -17.78, -5.87],
    [-0.1096, 0.1750, -0.2917, -0.0567, -19.63, -2.80],
    [-0.0050, 0.2275, -0.2991, 0.0184, -21.53, 1.85],
    [0.1217, 0.2164, -0.2870, 0.0935, -18.09, 6.15],
    [0.2341, 0.1339, -0.2564, 0.1646, -13.13, 8.81],
    [0.2657, 0.0956, -0.1841, 0.2347, -8.75, 9.68],
    [0.2912, 0.0503, -0.0955, 0.2766, -4.36, 10.26],
    [0.3087, 0.0000, 0.0000, 0.2870, 0.04, 10.34],
    [0.3012, -0.0397, 0.0874, 0.2766, 4.28, 10.34],
    [0.2886, -0.0775, 0.1686, 0.2399, 8.50, 9.80],
    [0.2622, -0.1282, 0.2353, 0.1797, 12.76, 8.67],
    [0.1395, -0.2335, 0.2759, 0.1063, 17.68, 6.36],
    [-0.0089, -0.2523, 0.2943, 0.0246, 21.30, 2.38],
];
/// Frame 361 ("centre"): the hub ring at the hub.
const HUB_M: [f64; 6] = [-0.2329, 0.0, 0.0, -0.1813, 0.11, -0.26];

// --- slots, angles and text rows ------------------------------------------------------------------------------------------
/// The pointer's ellipse (half-axes, stage px): the angle is measured on it, so the zones follow the wheel's tilt.
pub const PTR_RX: f64 = 21.7;
pub const PTR_RY: f64 = 10.6;
/// Within this fraction of the pointer's ellipse around the hub nothing is aimed at (the hub ring shows).
pub const DEAD: f64 = 0.45;
/// The middle of each slot's 60 degree zone (0 = right, 90 = up, counter-clockwise on screen).
pub const SLOT_DEG: [f64; 6] = [0.0, 300.0, 240.0, 180.0, 120.0, 60.0];
/// Where each slot's text starts (right slots, left-aligned) or ends (left slots, right-aligned), stage x from the hub:
/// the game's text boxes (sprites 71 / 79) plus their 2 px inset.
pub const TEXT_X: [f64; 6] = [96.4, 90.4, -89.8, -95.8, -81.8, 80.4];
/// The middle of each slot's text row (the capitals' middle), stage y from the hub: rows at stage y 587.9 / 620.9 / 654.0
/// (box tops), 22 px text.
pub const TEXT_Y: [f64; 6] = [1.5, 34.6, 34.6, 1.5, -31.5, -31.5];
/// The rows' pitch (stage px) and the game's text size.
pub const ROW_PITCH: f64 = 33.05;
pub const TEXT_PX: f64 = 22.0;

/// The slot of the 60 degree zone `deg` falls in: slot 0 330..30, 5 30..90, 4 90..150, 3 150..210, 2 210..270,
/// 1 270..330 (each zone includes its first edge).
pub fn slot_of_deg(deg: f64) -> usize {
    let d = deg.rem_euclid(360.0);
    if !(30.0..330.0).contains(&d) {
        0
    } else if d < 90.0 {
        5
    } else if d < 150.0 {
        4
    } else if d < 210.0 {
        3
    } else if d < 270.0 {
        2
    } else {
        1
    }
}

/// The angle (degrees, 0..360, 0 = right, 90 = up) of a point `dx`, `dy` stage px from the hub (y down), measured on the
/// pointer's ellipse: the point is first divided by the ellipse's half-axes, so a point on the ellipse at the pointer's
/// 60 degree frame reads 60. None inside the dead zone (`DEAD` of the ellipse).
pub fn angle_deg(dx: f64, dy: f64) -> Option<f64> {
    let (ex, ey) = (dx / PTR_RX, -dy / PTR_RY);
    if ex.hypot(ey) < DEAD {
        return None;
    }
    Some(ey.atan2(ex).to_degrees().rem_euclid(360.0))
}

// --- levels and what their slots do ---------------------------------------------------------------------------------------
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Level {
    /// Closed: the wheel with nothing on it.
    #[default]
    Rest,
    /// Level 1: Session (left) and Power (right).
    Top,
    /// Level 2.
    Session,
    Power,
}

/// The game's reply states that colour a slot: normal, "charm" (paragon, blue) and "intimidate" (renegade, red).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Accent {
    Normal,
    Charm,
    Intimidate,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    Open(Level),
    Back,
    Act(Action),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Entry {
    pub label: &'static str,
    pub choice: Choice,
    pub accent: Accent,
    /// The icon drawn inline with the label (the first name the theme has; owner, 2026-11-21).
    pub icons: &'static [&'static str],
}

fn entry(label: &'static str, choice: Choice, accent: Accent) -> Option<Entry> {
    Some(Entry { label, choice, accent, icons: icons_of(choice) })
}

/// A reply's icon names: an action's are those of its old power button (`layout::POWER`), so both look the same.
fn icons_of(choice: Choice) -> &'static [&'static str] {
    match choice {
        Choice::Open(Level::Power) => &["system-shutdown"],
        Choice::Open(_) => &["system-switch-user", "system-users", "user-identity"],
        Choice::Back => &["go-previous", "draw-arrow-back", "arrow-left"],
        Choice::Act(a) => crate::layout::POWER.iter().find(|b| b.action == a).map_or(&[], |b| b.icons),
    }
}

/// The replies of a level by slot (None: the slot is hidden, as the game hides unused replies). Owner, 2026-11-21:
/// Session = Lock upper-left, Log Out left, Save Session lower-left, Switch User lower-right, Back right; Power = Sleep
/// upper-right, Hibernate right, Restart lower-right, Shut Down lower-left, Back left. The ones that end the session look
/// "intimidate", Lock looks "charm".
pub fn entries(level: Level) -> [Option<Entry>; 6] {
    use Accent::{Charm, Intimidate, Normal};
    match level {
        Level::Rest => [None; 6],
        Level::Top => [entry("Power", Choice::Open(Level::Power), Normal), None, None, entry("Session", Choice::Open(Level::Session), Normal), None, None],
        Level::Session => [
            entry("Back", Choice::Back, Normal),
            entry("Switch User", Choice::Act(Action::SwitchUser), Normal),
            entry("Save Session", Choice::Act(Action::SaveSession), Normal),
            entry("Log Out", Choice::Act(Action::LogOut), Intimidate),
            entry("Lock", Choice::Act(Action::Lock), Charm),
            None,
        ],
        Level::Power => [
            entry("Hibernate", Choice::Act(Action::Hibernate), Normal),
            entry("Restart", Choice::Act(Action::Restart), Intimidate),
            entry("Shut Down", Choice::Act(Action::ShutDown), Intimidate),
            entry("Back", Choice::Back, Normal),
            None,
            entry("Sleep", Choice::Act(Action::Sleep), Normal),
        ],
    }
}

/// Whether slot `slot` has a reply at `level`.
pub fn visible(level: Level, slot: usize) -> bool {
    entries(level).get(slot).is_some_and(Option::is_some)
}

/// Whether a slot's reply cannot be chosen (the game's "illegal": dark text, choosing does nothing): Hibernate when the
/// machine cannot hibernate.
pub fn illegal(e: &Entry, can_hibernate: bool) -> bool {
    e.choice == Choice::Act(Action::Hibernate) && !can_hibernate
}

/// What choosing a slot does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// Nothing (a hidden or illegal slot).
    Stay,
    /// The wheel swaps to another level.
    Go(Level),
    /// Run this session / power action (the wheel then returns to rest with the launcher).
    Run(Action),
    /// The first choice of an action that needs "click again" (`needs_confirm`): nothing runs, the reply now shows its
    /// confirm look and the caller starts the timeout timer (`State::expire`).
    Confirm(Action),
}

/// How long a reply stays in its confirm state, and how long after entering it a second choice does not yet count (so
/// one fast double-click cannot run Hibernate).
pub const CONFIRM_TTL: Duration = Duration::from_secs(4);
pub const CONFIRM_MIN: Duration = Duration::from_millis(250);

/// The actions that act WITHOUT a KDE prompt and are not excluded by the owner: Sleep, Hibernate, Switch User. (Lock and
/// Save Session are harmless; Log Out, Restart and Shut Down already go through KDE's LogoutPrompt.)
pub fn needs_confirm(a: Action) -> bool {
    matches!(a, Action::Sleep | Action::Hibernate | Action::SwitchUser)
}

/// A reply's label while it waits for the second choice.
pub fn confirm_label(label: &str) -> String {
    format!("{label}? (click again)")
}

/// The reply waiting for its second choice: where, and since when.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Confirm {
    pub level: Level,
    pub slot: usize,
    pub since: Instant,
}

pub fn choose(level: Level, slot: usize, can_hibernate: bool) -> Outcome {
    let Some(Some(e)) = entries(level).get(slot).copied() else { return Outcome::Stay };
    match e.choice {
        _ if illegal(&e, can_hibernate) => Outcome::Stay,
        Choice::Open(l) => Outcome::Go(l),
        Choice::Back => Outcome::Go(Level::Top),
        Choice::Act(a) => Outcome::Run(a),
    }
}

/// Escape: one level back (level 2 -> level 1 -> rest).
pub fn back(level: Level) -> Level {
    match level {
        Level::Session | Level::Power => Level::Top,
        Level::Top | Level::Rest => Level::Rest,
    }
}

// --- keyboard ------------------------------------------------------------------------------------------------------------
/// Which side (false = left, true = right) and row (0 top .. 2 bottom) slot `i` is in.
const SIDE_ROW: [(bool, usize); 6] = [(true, 1), (true, 2), (false, 2), (false, 1), (false, 0), (true, 0)];

fn slot_at(right: bool, row: usize) -> usize {
    (0..6).find(|&s| SIDE_ROW[s] == (right, row)).unwrap_or(0)
}

/// The selection after an arrow key: Up / Down move along the selected slot's side, Left / Right jump to the other side
/// (the nearest row, the upper one on a tie); with nothing selected the key picks the slot that way. Only slots with a
/// reply are ever selected; a key with nowhere to go keeps the selection.
pub fn nav(level: Level, sel: Option<usize>, dir: Nav) -> Option<usize> {
    let vis = |s: &usize| visible(level, *s);
    match sel.filter(vis) {
        None => {
            let order: [usize; 6] = match dir {
                Nav::Right => [0, 5, 1, 3, 4, 2],
                Nav::Left => [3, 4, 2, 0, 5, 1],
                Nav::Up => [5, 4, 0, 3, 1, 2],
                Nav::Down => [1, 2, 0, 3, 5, 4],
            };
            order.into_iter().find(vis)
        }
        Some(s) => {
            let (right, row) = SIDE_ROW[s];
            let found = match dir {
                Nav::Up => (0..row).rev().map(|r| slot_at(right, r)).find(vis),
                Nav::Down => (row + 1..3).map(|r| slot_at(right, r)).find(vis),
                Nav::Left | Nav::Right if right == (dir == Nav::Right) => None,
                Nav::Left | Nav::Right => {
                    let mut rows = [0usize, 1, 2];
                    rows.sort_by_key(|r| (r.abs_diff(row), *r));
                    rows.into_iter().map(|r| slot_at(!right, r)).find(vis)
                }
            };
            found.or(Some(s))
        }
    }
}

// --- where it is and what is under the pointer ----------------------------------------------------------------------------
/// The wheel on the sheet (built by `layout::wheel_place`): the hub, the sheet px per stage px, and the regions.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Place {
    pub hub: (f64, f64),
    pub u: f64,
    /// The ring's bounds.
    pub ring: Rect,
    /// Where the OPEN wheel stays open: the whole bar and the strip above it up to the top reply row, less `exclude`.
    pub rest: Rect,
    /// Where the CLOSED wheel opens: only the bar's black gap around the ring (with the ring itself), so the contact is
    /// intentional; the larger `rest` keeps it open once it is (owner, 2026-11-22).
    pub trigger: Rect,
    /// The middle of the "Power and session" label.
    pub rest_cy: f64,
    /// Each slot's arm (with its halo) and text box (from the text's start to the panel's inner edge, one row tall).
    pub arms: [Rect; 6],
    pub labels: [Rect; 6],
    /// Never the wheel, whatever else lies there: the bar's two emblems' hit boxes (`layout::emblem_boxes`), which stay
    /// usable while the wheel is open (the wheel closes when the pointer reaches one).
    pub exclude: [Rect; 2],
    /// The text sizes (sheet px): the replies, and the label at rest.
    pub text_px: f64,
    pub rest_px: f64,
}

impl Place {
    /// A hub-relative stage point on the sheet.
    pub fn pt(&self, x: f64, y: f64) -> (f64, f64) {
        (self.hub.0 + self.u * x, self.hub.1 + self.u * y)
    }

    /// The sheet rect of a hub-relative stage box (x0, y0, x1, y1).
    pub fn rect(&self, b: (f64, f64, f64, f64)) -> Rect {
        let (a, c) = (self.pt(b.0, b.1), self.pt(b.2, b.3));
        Rect::new(a.0, a.1, c.0 - a.0, c.1 - a.1)
    }
}

/// What the pointer aims at: the hub (nothing), or an angle.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub enum Aim {
    #[default]
    Hub,
    Deg(f64),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Pick {
    /// Not on the wheel (an open wheel closes).
    Outside,
    /// On the closed wheel (it opens).
    Rest,
    /// On the open wheel: the slot chosen by a click here (None: a hidden slot or the hub) and where the pointer aims.
    Open { slot: Option<usize>, aim: Aim },
}

/// What (x, y) (sheet px) is on the wheel at `level`. On the open wheel a visible slot's arm or text box picks that slot
/// (the text rows reach farther out than the 60 degree zones: "Restart" would otherwise read as the right-middle slot);
/// anywhere else on the ring and the rest area the angle from the hub does. The `exclude` boxes (the emblems) are never
/// the wheel, before anything else. The closed wheel opens only over its `trigger` (the black gap) or the ring.
pub fn pick(p: &Place, level: Level, x: f64, y: f64) -> Pick {
    if p.exclude.iter().any(|r| r.contains(x, y)) {
        return Pick::Outside;
    }
    if level == Level::Rest {
        return if p.trigger.contains(x, y) || p.ring.contains(x, y) { Pick::Rest } else { Pick::Outside };
    }
    for s in (0..6).filter(|&s| visible(level, s)) {
        if p.labels[s].contains(x, y) || p.arms[s].contains(x, y) {
            return Pick::Open { slot: Some(s), aim: Aim::Deg(SLOT_DEG[s]) };
        }
    }
    if !p.ring.contains(x, y) && !p.rest.contains(x, y) {
        return Pick::Outside;
    }
    match angle_deg((x - p.hub.0) / p.u, (y - p.hub.1) / p.u) {
        None => Pick::Open { slot: None, aim: Aim::Hub },
        Some(d) => {
            let s = slot_of_deg(d);
            Pick::Open { slot: visible(level, s).then_some(s), aim: Aim::Deg(d) }
        }
    }
}

/// The wheel's state: its level, the selected slot (never a hidden one), where the pointer aims, and the reply waiting for
/// its confirming second choice (part of the state so that a change of it redraws the sheet: `Ui::stamp` hashes this).
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct State {
    pub level: Level,
    pub sel: Option<usize>,
    pub aim: Aim,
    pub confirm: Option<Confirm>,
}

impl State {
    pub fn is_open(&self) -> bool {
        self.level != Level::Rest
    }

    /// The pointer moved to (x, y): the closed wheel opens under it, the open one follows it or closes when it left the
    /// wheel. Whether anything changed (the sheet needs drawing).
    pub fn follow(&mut self, p: &Place, x: f64, y: f64) -> bool {
        let before = *self;
        match pick(p, self.level, x, y) {
            Pick::Outside => *self = State::default(),
            Pick::Rest => {
                self.go(Level::Top);
                self.follow(p, x, y);
            }
            Pick::Open { slot, aim } => {
                self.sel = slot;
                self.aim = aim;
            }
        }
        // in the launcher's log, so a hover can be checked live (the recursion above opens; only the outer call logs)
        if before.is_open() != self.is_open() {
            let how = if self.is_open() { "opened" } else { "closed (pointer left it or reached an emblem)" };
            eprintln!("normandy-launcher: wheel {how} at ({x:.0}, {y:.0})");
        }
        *self != before
    }

    /// Swaps to `level` with nothing selected (and nothing waiting for a confirm: a level change cancels it).
    pub fn go(&mut self, level: Level) {
        *self = State { level, sel: None, aim: Aim::Hub, confirm: None };
    }

    /// The slot waiting for its second choice, if any.
    pub fn confirming(&self) -> Option<usize> {
        self.confirm.map(|c| c.slot)
    }

    /// Cancels a waiting confirm (Escape does this before it goes back a level). Whether there was one.
    pub fn cancel_confirm(&mut self) -> bool {
        self.confirm.take().is_some()
    }

    /// Ends a confirm older than `CONFIRM_TTL` at `now` (the timeout timer). Whether anything changed (redraw).
    pub fn expire(&mut self, now: Instant) -> bool {
        match self.confirm {
            Some(c) if now.saturating_duration_since(c.since) >= CONFIRM_TTL => {
                self.confirm = None;
                true
            }
            _ => false,
        }
    }

    /// Chooses slot `slot` at `now`: `choose`, plus the confirm state machine for the actions `needs_confirm`.
    ///   - the first choice of such a reply does not run it: `Confirm` (the state now waits for the same reply);
    ///   - the same reply again, at the same level, after `CONFIRM_MIN` and within `CONFIRM_TTL`: `Run`;
    ///   - the same reply again sooner than `CONFIRM_MIN`: `Stay`, the confirm keeps waiting (a double-click);
    ///   - an older confirm (timed out, maybe the timer has not fired yet) counts as none: this is a first choice;
    ///   - any other choice (another reply, Back, a hidden or illegal slot) cancels it, then behaves normally.
    pub fn choose(&mut self, slot: usize, can_hibernate: bool, now: Instant) -> Outcome {
        let outcome = choose(self.level, slot, can_hibernate);
        let waiting = self.confirm.take().filter(|c| c.level == self.level && c.slot == slot && now.saturating_duration_since(c.since) < CONFIRM_TTL);
        match outcome {
            Outcome::Run(a) if needs_confirm(a) => match waiting {
                Some(c) if now.saturating_duration_since(c.since) >= CONFIRM_MIN => Outcome::Run(a),
                Some(c) => {
                    self.confirm = Some(c);
                    Outcome::Stay
                }
                None => {
                    self.confirm = Some(Confirm { level: self.level, slot, since: now });
                    Outcome::Confirm(a)
                }
            },
            other => other,
        }
    }

    /// An arrow key on the open wheel.
    pub fn step(&mut self, dir: Nav) {
        self.sel = nav(self.level, self.sel, dir);
        self.aim = self.sel.map_or(Aim::Hub, |s| Aim::Deg(SLOT_DEG[s]));
    }
}

// --- drawing ---------------------------------------------------------------------------------------------------------------
/// A gradient stop: where (0..1), colour, alpha.
type Stop = (f64, u32, f64);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Look {
    Off,
    On,
    Charm,
    Intimidate,
}

/// The wedge's radial ramp per state (shape 8 family): an ellipse u = 53.8, v = 31.3 stage px round the centre below.
fn wedge_stops(look: Look) -> [Stop; 2] {
    match look {
        Look::Off => [(0.647, 0x7d4002, 0.902), (0.957, 0x4b1701, 1.0)],
        Look::On => [(0.651, 0xffee08, 0.8), (0.788, 0xffca06, 1.0)],
        Look::Charm => [(0.647, 0x00ffff, 1.0), (0.957, 0x00cccc, 1.0)],
        Look::Intimidate => [(0.651, 0xfe9292, 1.0), (0.788, 0xcc3333, 1.0)],
    }
}

/// The arm's ramp per state, along the arm from its inner end (0) to its outer end (1). The game's Off / Charm /
/// Intimidate arm ramps are radial with centres the survey did not record, so they are laid along the arm (the same
/// stops, darker outward); On is the game's horizontal ramp, #ffca06 at the wedge and #ffee08 a0.8 farther out.
fn arm_stops(look: Look) -> [Stop; 2] {
    match look {
        Look::Off => [(0.647, 0x7d4002, 0.902), (0.957, 0x4b1701, 1.0)],
        Look::On => [(0.212, 0xffca06, 1.0), (0.349, 0xffee08, 0.8)],
        Look::Charm => [(0.647, 0x00ffff, 1.0), (0.957, 0x00cccc, 1.0)],
        Look::Intimidate => [(0.651, 0xed5f5f, 1.0), (0.788, 0xcc3333, 1.0)],
    }
}

/// The glow behind a lit wedge (texture Conversation_I9, a soft crescent of max alpha 0.61, ~#f9f900, tinted #00ffff for
/// charm and #ff3333 for intimidate); approximated by the wedge stroked wide and translucent.
fn glow_rgb(look: Look) -> u32 {
    match look {
        Look::Charm => 0x00ffff,
        Look::Intimidate => 0xff3333,
        _ => 0xf9f900,
    }
}

/// Text colours (unselected, selected) of the game's text sprites.
fn text_rgb(accent: Accent, illegal: bool) -> (u32, u32) {
    match accent {
        _ if illegal => (0x333333, 0x333333),
        Accent::Normal => (0x99cccc, 0xffcc00),
        Accent::Charm => (0x006699, 0x47c7fc),
        Accent::Intimidate => (0x930606, 0xfc5847),
    }
}

/// The label under the closed wheel.
pub const REST_LABEL: &str = "Power and session";

const fn rgb(v: u32) -> Rgb {
    Rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
}

fn add_stops(g: &gtk::cairo::Gradient, stops: &[Stop]) {
    g.set_extend(Extend::Pad);
    for &(at, c, a) in stops {
        let c = rgb(c);
        g.add_color_stop_rgba(at, c.0 as f64 / 255.0, c.1 as f64 / 255.0, c.2 as f64 / 255.0, a);
    }
}

/// Fills `d` (stage px, in the current hub-relative stage space) with a flat colour, even-odd.
fn fill_flat(cr: &Context, d: &str, c: u32, alpha: f64) {
    crate::view::trace(cr, d, &|x, y| (x, y));
    draw::set_source(cr, rgb(c), alpha);
    cr.set_fill_rule(FillRule::EvenOdd);
    let _ = cr.fill();
}

/// The pointer's matrix at `deg` (linear between the 15 degree frames).
fn pointer_matrix(deg: f64) -> [f64; 6] {
    let d = deg.rem_euclid(360.0);
    let i = (d / 15.0).floor() as usize % 24;
    let t = (d - i as f64 * 15.0) / 15.0;
    let (a, b) = (POINTER_M[i], POINTER_M[(i + 1) % 24]);
    std::array::from_fn(|k| a[k] + (b[k] - a[k]) * t)
}

/// Text whose capitals are centred on `cy`, with the game's 1 px black drop shadow.
#[allow(clippy::too_many_arguments)]
fn shadowed(cr: &Context, text: &str, x: f64, cy: f64, size: f64, align: Align, font: &str, c: u32) {
    let top = cy - 0.35 * size;
    draw::draw_text(cr, text, x + 1.0, top + 1.0, size, align, font, rgb(0x000000), 1.0);
    draw::draw_text(cr, text, x, top, size, align, font, rgb(c), 1.0);
}

/// Draws one of `names` (the first the theme has) into `r` (sheet px); nothing when the theme has none.
pub type DrawIcon<'a> = &'a dyn Fn(&Context, &[&str], Rect);

/// The inline icon's size and its gap to the text, as fractions of the text size.
const ICON_EM: f64 = 1.2;
const ICON_GAP_EM: f64 = 0.35;
/// An illegal reply's icon is dimmed like its dark text.
const ICON_ILLEGAL_ALPHA: f64 = 0.35;

/// Draws the wheel at `p` in state `st` (`font`: the launcher's body face; `icon`: draws a reply's inline icon). Order as
/// the movie: arms (under the ring), the pointer, the ring's black base, the dividers, the lit wedge's glow, the wedges;
/// then the text, each reply's icon on the ring's side of it.
pub fn draw(cr: &Context, p: &Place, st: &State, can_hibernate: bool, font: &str, icon: DrawIcon) {
    let ents = entries(st.level);
    // the look of each slot's wedge and arm: Off unless it is the selected reply
    // a reply waiting for its second choice is lit in the "intimidate" red whether or not it is the selected one
    let confirming = st.confirming();
    let look = |s: usize| -> Look {
        if confirming == Some(s) && ents[s].is_some() {
            return Look::Intimidate;
        }
        match (st.sel == Some(s), ents[s]) {
            (true, Some(e)) => match e.accent {
                _ if illegal(&e, can_hibernate) => Look::On,
                Accent::Normal => Look::On,
                Accent::Charm => Look::Charm,
                Accent::Intimidate => Look::Intimidate,
            },
            _ => Look::Off,
        }
    };
    let _ = cr.save();
    cr.translate(p.hub.0, p.hub.1);
    cr.scale(p.u, p.u);
    cr.set_line_cap(LineCap::Round);
    cr.set_line_join(LineJoin::Round);
    for s in (0..6).filter(|&s| ents[s].is_some()) {
        crate::view::trace(cr, ARM[s], &|x, y| (x, y));
        draw::set_source(cr, rgb(0x000000), 1.0);
        cr.set_line_width(ARM_HALO);
        let _ = cr.stroke_preserve();
        let _ = cr.fill();
        let (x0, _, x1, _) = ARM_BOUNDS[s];
        let (inner, outer) = if x0 > 0.0 { (x0, x1) } else { (x1, x0) };
        let g = LinearGradient::new(inner, 0.0, outer, 0.0);
        add_stops(&g, &arm_stops(look(s)));
        crate::view::trace(cr, ARM[s], &|x, y| (x, y));
        let _ = cr.set_source(&g);
        cr.set_fill_rule(FillRule::EvenOdd);
        let _ = cr.fill();
    }
    // the pointer (frame = degrees + 1) or the hub ring (frame 361)
    let _ = cr.save();
    let m = match st.aim {
        Aim::Deg(d) if st.is_open() => pointer_matrix(d),
        _ => HUB_M,
    };
    cr.transform(Matrix::new(m[0], m[1], m[2], m[3], m[4], m[5]));
    if matches!(st.aim, Aim::Deg(_)) && st.is_open() {
        fill_flat(cr, POINTER, AMBER, 1.0);
        fill_flat(cr, POINTER_IN, AMBER, 0.49803922);
        let _ = cr.restore();
    } else {
        fill_flat(cr, HUB, AMBER, 1.0);
        fill_flat(cr, HUB_HOLE, AMBER, 0.49803922);
        crate::view::trace(cr, HUB_HOLE, &|x, y| (x, y));
        let _ = cr.restore();
        // the 1 px outline (1 sheet px: the stage space is `u` sheet px per unit; the path keeps its place across the
        // restore)
        draw::set_source(cr, rgb(0xffffff), 0.2);
        cr.set_line_width(1.0 / p.u);
        let _ = cr.stroke();
    }
    fill_flat(cr, RING, 0x000000, 1.0);
    fill_flat(cr, DIVIDERS, 0x000000, 1.0);
    for s in [st.sel, confirming].into_iter().flatten().filter(|&s| ents[s].is_some()) {
        let c = glow_rgb(look(s));
        for (w, a) in [(9.0, 0.10), (6.0, 0.14), (3.0, 0.2)] {
            crate::view::trace(cr, WEDGE[s], &|x, y| (x, y));
            draw::set_source(cr, rgb(c), a);
            cr.set_line_width(w);
            let _ = cr.stroke();
        }
    }
    for s in 0..6 {
        // the radial ramp's centre: hub-relative (0.7, 5.5) for the mirrored (right) slots, (-0.3, 5.5) for the left
        let cx = if SIDE_ROW[s].0 { 0.7 } else { -0.3 };
        let g = RadialGradient::new(0.0, 0.0, 0.0, 0.0, 0.0, 1.0);
        add_stops(&g, &wedge_stops(look(s)));
        g.set_matrix(Matrix::new(1.0 / 53.8, 0.0, 0.0, 1.0 / 31.3, -cx / 53.8, -5.5 / 31.3));
        crate::view::trace(cr, WEDGE[s], &|x, y| (x, y));
        let _ = cr.set_source(&g);
        cr.set_fill_rule(FillRule::EvenOdd);
        let _ = cr.fill();
    }
    let _ = cr.restore();

    if !st.is_open() {
        shadowed(cr, REST_LABEL, p.hub.0, p.rest_cy, p.rest_px, Align::Center, font, 0x99cccc);
        return;
    }
    for (s, e) in ents.iter().enumerate() {
        let Some(e) = e else { continue };
        let waiting = confirming == Some(s);
        let (unsel, sel) = text_rgb(if waiting { Accent::Intimidate } else { e.accent }, illegal(e, can_hibernate));
        let c = if st.sel == Some(s) || waiting { sel } else { unsel };
        let (x, cy) = p.pt(TEXT_X[s], TEXT_Y[s]);
        let b = p.labels[s];
        // the icon where the text began (next to the arm), the text moved out by the icon and the gap
        let (size, gap) = ((p.text_px * ICON_EM).round(), (p.text_px * ICON_GAP_EM).round());
        let right = TEXT_X[s] > 0.0;
        let icon_x = if right { x } else { x - size };
        let text_x = if right { x + size + gap } else { x - size - gap };
        let (align, room) = if right { (Align::Left, b.right() - text_x) } else { (Align::Right, text_x - b.x) };
        let r = Rect::new(icon_x, cy - size / 2.0, size, size);
        if illegal(e, can_hibernate) {
            cr.push_group();
            icon(cr, e.icons, r);
            let _ = cr.pop_group_to_source();
            let _ = cr.paint_with_alpha(ICON_ILLEGAL_ALPHA);
        } else {
            icon(cr, e.icons, r);
        }
        // the confirm label is longer than the reply's name: it may reach out to the bar's emblem (drawing only; the pick
        // boxes are unchanged), is set smaller (down to 75%) if it still does not fit, and fit_label ellipsizes the rest
        let (full, room, px) = if waiting {
            let full = confirm_label(e.label);
            let limit = p.exclude.iter().filter(|r| if right { r.x > text_x } else { r.right() < text_x }).map(|r| if right { r.x - text_x } else { text_x - r.right() }).fold(f64::MAX, f64::min);
            let room = if limit == f64::MAX { room } else { room.max(limit - 4.0 * p.u) };
            let w = draw::measure_text_width(cr, &full, font, p.text_px);
            (full, room, if w > room { (p.text_px * room / w).max(p.text_px * 0.75) } else { p.text_px })
        } else {
            (e.label.to_string(), room, p.text_px)
        };
        let text = draw::fit_label(cr, "", &full, "", font, px, room.max(0.0));
        shadowed(cr, &text, text_x, cy, px, align, font, c);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_reply_has_an_inline_icon_and_actions_share_their_buttons() {
        for level in [Level::Top, Level::Session, Level::Power] {
            for e in entries(level).into_iter().flatten() {
                assert!(!e.icons.is_empty(), "{} has no icon", e.label);
                if let Choice::Act(a) = e.choice {
                    let button = crate::layout::POWER.iter().find(|b| b.action == a).unwrap();
                    assert_eq!(e.icons, button.icons, "{} looks like its power button", e.label);
                }
            }
        }
    }

    #[test]
    fn every_zone_boundary_belongs_to_the_zone_it_starts() {
        for (deg, slot) in [(0.0, 0), (29.999, 0), (30.0, 5), (89.999, 5), (90.0, 4), (149.999, 4), (150.0, 3), (209.999, 3), (210.0, 2), (269.999, 2), (270.0, 1), (329.999, 1), (330.0, 0), (359.999, 0), (360.0, 0), (-1.0, 0)] {
            assert_eq!(slot_of_deg(deg), slot, "{deg} degrees");
        }
        for s in 0..6 {
            assert_eq!(slot_of_deg(SLOT_DEG[s]), s, "slot {s}'s own middle");
        }
    }

    #[test]
    fn the_angle_is_measured_on_the_pointers_ellipse() {
        // a point on the ellipse at 30 degrees reads 30, although its plain (circular) angle is much flatter
        let (dx, dy) = (PTR_RX * 30f64.to_radians().cos(), -PTR_RY * 30f64.to_radians().sin());
        assert!((angle_deg(dx, dy).unwrap() - 30.0).abs() < 1e-9);
        assert!(dy.atan2(dx).to_degrees().abs() < 16.0, "the plain angle would be about 15.5");
        // the zone boundaries on the ellipse, just either side
        for (edge, below, above) in [(30.0, 0, 5), (90.0, 5, 4), (150.0, 4, 3), (210.0, 3, 2), (270.0, 2, 1), (330.0, 1, 0)] {
            for (d, want) in [(edge - 0.5, below), (edge + 0.5, above)] {
                let r = 2.0;
                let a = f64::to_radians(d);
                let deg = angle_deg(r * PTR_RX * a.cos(), -r * PTR_RY * a.sin()).unwrap();
                assert_eq!(slot_of_deg(deg), want, "{d} degrees");
            }
        }
        // up and down on screen are 90 and 270; within the dead zone nothing
        assert!((angle_deg(0.0, -20.0).unwrap() - 90.0).abs() < 1e-9);
        assert!((angle_deg(0.0, 20.0).unwrap() - 270.0).abs() < 1e-9);
        assert_eq!(angle_deg(PTR_RX * 0.4, 0.0), None);
    }

    #[test]
    fn levels_swap_and_go_back() {
        assert_eq!(choose(Level::Top, 3, true), Outcome::Go(Level::Session));
        assert_eq!(choose(Level::Top, 0, true), Outcome::Go(Level::Power));
        assert_eq!(choose(Level::Session, 0, true), Outcome::Go(Level::Top), "Back");
        assert_eq!(choose(Level::Power, 3, true), Outcome::Go(Level::Top), "Back");
        assert_eq!(choose(Level::Session, 4, true), Outcome::Run(Action::Lock));
        assert_eq!(choose(Level::Session, 3, true), Outcome::Run(Action::LogOut));
        assert_eq!(choose(Level::Session, 2, true), Outcome::Run(Action::SaveSession));
        assert_eq!(choose(Level::Session, 1, true), Outcome::Run(Action::SwitchUser));
        assert_eq!(choose(Level::Power, 5, true), Outcome::Run(Action::Sleep));
        assert_eq!(choose(Level::Power, 0, true), Outcome::Run(Action::Hibernate));
        assert_eq!(choose(Level::Power, 1, true), Outcome::Run(Action::Restart));
        assert_eq!(choose(Level::Power, 2, true), Outcome::Run(Action::ShutDown));
        // illegal Hibernate and hidden slots do nothing
        assert_eq!(choose(Level::Power, 0, false), Outcome::Stay);
        assert_eq!(choose(Level::Power, 4, true), Outcome::Stay);
        assert_eq!(choose(Level::Top, 1, true), Outcome::Stay);
        assert_eq!(choose(Level::Rest, 0, true), Outcome::Stay);
        assert_eq!(back(Level::Power), Level::Top);
        assert_eq!(back(Level::Session), Level::Top);
        assert_eq!(back(Level::Top), Level::Rest);
        assert_eq!(back(Level::Rest), Level::Rest);
    }

    #[test]
    fn the_keys_move_between_visible_slots_only() {
        use Nav::*;
        // level 1: only Session (3) and Power (0)
        assert_eq!(nav(Level::Top, None, Right), Some(0));
        assert_eq!(nav(Level::Top, None, Left), Some(3));
        assert_eq!(nav(Level::Top, None, Up), Some(0));
        assert_eq!(nav(Level::Top, Some(0), Left), Some(3));
        assert_eq!(nav(Level::Top, Some(3), Right), Some(0));
        assert_eq!(nav(Level::Top, Some(0), Up), Some(0), "nothing above Power");
        assert_eq!(nav(Level::Top, Some(0), Down), Some(0));
        // level 2 Power: Sleep 5 / Hibernate 0 / Restart 1 right, Back 3 / Shut Down 2 left
        assert_eq!(nav(Level::Power, Some(0), Up), Some(5));
        assert_eq!(nav(Level::Power, Some(0), Down), Some(1));
        assert_eq!(nav(Level::Power, Some(5), Left), Some(3), "no upper-left: the nearest row");
        assert_eq!(nav(Level::Power, Some(1), Left), Some(2));
        assert_eq!(nav(Level::Power, Some(3), Up), Some(3), "slot 4 is hidden");
        assert_eq!(nav(Level::Power, Some(2), Up), Some(3));
        // level 2 Session: Lock 4 / Log Out 3 / Save 2 left, Back 0 / Switch User 1 right
        assert_eq!(nav(Level::Session, Some(4), Right), Some(0));
        assert_eq!(nav(Level::Session, Some(0), Up), Some(0), "slot 5 is hidden");
        assert_eq!(nav(Level::Session, None, Up), Some(4));
        // a stale selection of a hidden slot is replaced
        assert_eq!(nav(Level::Top, Some(4), Right), Some(0));
    }

    fn place() -> Place {
        let u = 2.0;
        let mut p = Place {
            hub: (500.0, 300.0),
            u,
            ring: Rect::new(0.0, 0.0, 0.0, 0.0),
            rest: Rect::new(0.0, 0.0, 0.0, 0.0),
            trigger: Rect::new(0.0, 0.0, 0.0, 0.0),
            rest_cy: 0.0,
            arms: [Rect::new(0.0, 0.0, 0.0, 0.0); 6],
            labels: [Rect::new(0.0, 0.0, 0.0, 0.0); 6],
            exclude: [Rect::new(0.0, 0.0, 0.0, 0.0); 2],
            text_px: 22.0 * u,
            rest_px: 10.0,
        };
        p.ring = p.rect(RING_BOUNDS);
        p.rest = p.ring;
        p.trigger = p.ring;
        for s in 0..6 {
            p.arms[s] = p.rect(ARM_BOUNDS[s]);
            let (x0, x1) = if TEXT_X[s] > 0.0 { (TEXT_X[s] - 2.0, 300.0) } else { (-300.0, TEXT_X[s] + 2.0) };
            p.labels[s] = p.rect((x0, TEXT_Y[s] - ROW_PITCH / 2.0, x1, TEXT_Y[s] + ROW_PITCH / 2.0));
        }
        p
    }

    #[test]
    fn hidden_slots_are_never_selected() {
        let p = place();
        for level in [Level::Top, Level::Session, Level::Power] {
            for i in 0..720 {
                let a = (i as f64 * 0.5).to_radians();
                for r in [0.3, 1.0, 1.5, 2.2] {
                    let (x, y) = p.pt(r * PTR_RX * a.cos(), -r * PTR_RY * a.sin());
                    if let Pick::Open { slot: Some(s), .. } = pick(&p, level, x, y) {
                        assert!(visible(level, s), "{level:?} slot {s}");
                    }
                }
            }
            for dir in [Nav::Left, Nav::Right, Nav::Up, Nav::Down] {
                for sel in [None, Some(0), Some(1), Some(2), Some(3), Some(4), Some(5)] {
                    if let Some(s) = nav(level, sel, dir) {
                        assert!(visible(level, s), "{level:?} {sel:?} {dir:?} -> {s}");
                    }
                }
            }
        }
        let mut st = State { level: Level::Top, ..State::default() };
        // the pointer over the hidden lower-right zone: aimed at, not selected
        let (x, y) = p.pt(1.5 * PTR_RX * 300f64.to_radians().cos(), -1.5 * PTR_RY * 300f64.to_radians().sin());
        st.follow(&p, x, y);
        assert_eq!(st.sel, None);
        assert!(matches!(st.aim, Aim::Deg(_)));
    }

    #[test]
    fn every_label_picks_its_own_slot() {
        let p = place();
        for level in [Level::Top, Level::Session, Level::Power] {
            for s in (0..6).filter(|&s| visible(level, s)) {
                let b = p.labels[s];
                let (x, y) = p.pt(TEXT_X[s], TEXT_Y[s]);
                let far = if TEXT_X[s] > 0.0 { x + 60.0 * p.u } else { x - 60.0 * p.u };
                for px in [x + (far - x) * 0.1, (x + far) / 2.0, far] {
                    assert_eq!(pick(&p, level, px, y), Pick::Open { slot: Some(s), aim: Aim::Deg(SLOT_DEG[s]) }, "{level:?} slot {s}");
                }
                assert!(b.contains(far, y));
            }
        }
    }

    #[test]
    fn the_excluded_boxes_are_never_the_wheel() {
        let mut p = place();
        // a hover area far wider than the ring (the bar), with an emblem box at each end and one over the ring's edge
        p.rest = Rect::new(p.hub.0 - 400.0, p.hub.1 - 80.0, 800.0, 160.0);
        p.exclude = [Rect::new(p.hub.0 - 380.0, p.hub.1 - 20.0, 40.0, 40.0), Rect::new(p.ring.right() - 10.0, p.hub.1 - 5.0, 40.0, 40.0)];
        for b in p.exclude {
            let (x, y) = (b.x + b.w / 2.0, b.y + b.h / 2.0);
            for level in [Level::Rest, Level::Top, Level::Session, Level::Power] {
                assert_eq!(pick(&p, level, x, y), Pick::Outside, "{level:?}: over the ring, a label or the rest area");
            }
        }
        // beside them: the wide area does not open the closed wheel (only the trigger, here the ring, does) but keeps the
        // open one open (owner, 2026-11-22: the contact must be intentional)
        assert_eq!(pick(&p, Level::Rest, p.hub.0 - 300.0, p.hub.1), Pick::Outside, "the wide area alone does not open it");
        assert_eq!(pick(&p, Level::Rest, p.ring.x + 2.0, p.hub.1), Pick::Rest, "the trigger opens it");
        assert!(matches!(pick(&p, Level::Top, p.hub.0 - 300.0, p.hub.1), Pick::Open { .. }), "the wide area keeps it open");
        // the open wheel closes when the pointer reaches an excluded box, and a closed one does not open there
        let mut st = State::default();
        assert!(!st.follow(&p, p.hub.0 - 300.0, p.hub.1) && !st.is_open(), "hovering the wide area first: still closed");
        assert!(st.follow(&p, p.ring.x + 2.0, p.hub.1) && st.is_open(), "the ring opens it");
        st.follow(&p, p.hub.0 - 300.0, p.hub.1);
        assert!(st.is_open(), "moving out over the wide area: it stays open");
        assert!(st.follow(&p, p.hub.0 - 360.0, p.hub.1) && !st.is_open(), "reaching the box closes it");
        assert!(!st.follow(&p, p.hub.0 - 360.0, p.hub.1) && !st.is_open(), "and it stays closed there");
    }

    #[test]
    fn hovering_opens_and_leaving_closes() {
        let p = place();
        let mut st = State::default();
        // on the closed wheel's right side: opens level 1 with Power selected at once
        let (x, y) = p.pt(42.0, 0.0);
        assert!(st.follow(&p, x, y));
        assert_eq!((st.level, st.sel), (Level::Top, Some(0)));
        // the hub: nothing selected, the hub ring shows
        let (x, y) = p.pt(0.0, 0.0);
        st.follow(&p, x, y);
        assert_eq!((st.sel, st.aim), (None, Aim::Hub));
        // away from the wheel: rest
        st.follow(&p, 0.0, 0.0);
        assert_eq!(st, State::default());
        // at rest, a point away from it changes nothing
        assert!(!st.follow(&p, 0.0, 0.0));
    }

    // --- "click again" ---------------------------------------------------------------------------------------------------
    fn at(level: Level) -> State {
        State { level, ..State::default() }
    }
    const LATER: Duration = Duration::from_millis(400);

    #[test]
    fn only_the_actions_without_a_kde_prompt_need_a_second_choice() {
        for (a, yes) in [
            (Action::Sleep, true),
            (Action::Hibernate, true),
            (Action::SwitchUser, true),
            (Action::Lock, false),
            (Action::SaveSession, false),
            (Action::LogOut, false),
            (Action::Restart, false),
            (Action::ShutDown, false),
        ] {
            assert_eq!(needs_confirm(a), yes, "{a:?}");
        }
        assert_eq!(confirm_label("Hibernate"), "Hibernate? (click again)");
    }

    #[test]
    fn the_first_choice_confirms_and_the_second_after_the_minimum_runs() {
        let t0 = Instant::now();
        for (level, slot, action) in [(Level::Power, 5, Action::Sleep), (Level::Power, 0, Action::Hibernate), (Level::Session, 1, Action::SwitchUser)] {
            let mut st = at(level);
            assert_eq!(st.choose(slot, true, t0), Outcome::Confirm(action));
            assert_eq!(st.confirming(), Some(slot));
            assert_eq!(st.choose(slot, true, t0 + LATER), Outcome::Run(action), "{action:?}");
            assert_eq!(st.confirming(), None, "running ends the confirm");
        }
    }

    #[test]
    fn a_fast_second_choice_does_nothing_and_a_later_one_still_counts() {
        let t0 = Instant::now();
        let mut st = at(Level::Power);
        st.choose(0, true, t0);
        let fast = t0 + CONFIRM_MIN - Duration::from_millis(1);
        assert_eq!(st.choose(0, true, fast), Outcome::Stay, "a double-click does not run Hibernate");
        assert_eq!(st.confirming(), Some(0), "and the confirm keeps waiting");
        assert_eq!(st.choose(0, true, t0 + CONFIRM_MIN), Outcome::Run(Action::Hibernate));
    }

    #[test]
    fn the_confirm_times_out() {
        let t0 = Instant::now();
        let mut st = at(Level::Power);
        st.choose(5, true, t0);
        assert!(!st.expire(t0 + CONFIRM_TTL - Duration::from_millis(1)));
        assert_eq!(st.confirming(), Some(5));
        assert!(st.expire(t0 + CONFIRM_TTL), "the timer ends it and asks for a redraw");
        assert_eq!(st.confirming(), None);
        assert!(!st.expire(t0 + CONFIRM_TTL), "nothing left to end");
        // a click after the timeout (before any timer fired) is a first choice again, not a run
        st.choose(5, true, t0);
        assert_eq!(st.choose(5, true, t0 + CONFIRM_TTL + Duration::from_millis(1)), Outcome::Confirm(Action::Sleep));
    }

    #[test]
    fn another_reply_back_or_a_hidden_slot_cancels_the_confirm() {
        let t0 = Instant::now();
        // another reply behaves normally: a plain action runs, Back goes up, and the confirm is gone
        for (slot, want) in [(1, Outcome::Run(Action::Restart)), (3, Outcome::Go(Level::Top)), (4, Outcome::Stay)] {
            let mut st = at(Level::Power);
            st.choose(5, true, t0);
            assert_eq!(st.choose(slot, true, t0 + LATER), want, "slot {slot}");
            assert_eq!(st.confirming(), None, "slot {slot}");
        }
        // another confirm-type reply enters its OWN confirm, and the first one needs a fresh pair of choices
        let mut st = at(Level::Power);
        st.choose(5, true, t0);
        assert_eq!(st.choose(0, true, t0 + LATER), Outcome::Confirm(Action::Hibernate));
        assert_eq!(st.confirming(), Some(0));
        assert_eq!(st.choose(5, true, t0 + 2 * LATER), Outcome::Confirm(Action::Sleep), "Sleep's own confirm was cancelled");
    }

    #[test]
    fn escape_a_level_change_and_leaving_cancel_the_confirm() {
        let t0 = Instant::now();
        let p = place();
        let mut st = at(Level::Power);
        st.choose(5, true, t0);
        assert!(st.cancel_confirm(), "Escape cancels it first ...");
        assert!(!st.cancel_confirm(), "... and only then goes back a level (the caller)");
        assert_eq!(st.level, Level::Power);
        st.choose(5, true, t0);
        st.go(Level::Top);
        assert_eq!(st.confirming(), None, "a level change");
        let mut st = at(Level::Power);
        st.choose(5, true, t0);
        st.follow(&p, 0.0, 0.0);
        assert_eq!(st, State::default(), "the pointer left the wheel (hide and rest reset to the default too)");
        // staying on the wheel keeps it
        let mut st = at(Level::Power);
        st.choose(5, true, t0);
        let (x, y) = p.pt(42.0, 0.0);
        st.follow(&p, x, y);
        assert_eq!(st.confirming(), Some(5));
    }

    #[test]
    fn an_illegal_hibernate_does_nothing_and_has_no_confirm() {
        let t0 = Instant::now();
        let mut st = at(Level::Power);
        assert_eq!(st.choose(0, false, t0), Outcome::Stay);
        assert_eq!(st.confirming(), None);
        assert_eq!(st.choose(0, false, t0 + LATER), Outcome::Stay);
    }

    #[test]
    fn the_same_slot_at_another_level_is_not_the_confirm() {
        let t0 = Instant::now();
        let mut st = at(Level::Power);
        st.choose(5, true, t0);
        // (go() clears it; a stale confirm for another level must not match either)
        st.level = Level::Session;
        assert_eq!(st.choose(1, true, t0 + LATER), Outcome::Confirm(Action::SwitchUser));
    }

    #[test]
    fn the_confirm_lights_the_reply_red_and_reads_click_again() {
        // the look: the waiting reply is Intimidate whatever its accent, and the text is the confirm label
        let st = State { confirm: Some(Confirm { level: Level::Power, slot: 0, since: Instant::now() }), ..at(Level::Power) };
        assert_eq!(st.confirming(), Some(0));
        assert_eq!(entries(Level::Power)[0].unwrap().accent, Accent::Normal, "Hibernate is normally not red");
        assert_eq!(text_rgb(Accent::Intimidate, false).1, 0xfc5847);
    }
}
