//! The part of the picture a drawing points at.

use crate::model::{Annotation, BBox, Point, Video};

/// Room left around a drawing, as a share of the video's longer side: 64 px of 1280.
const MARGIN: i64 = 20;
/// A point says where to look but not how much, so it gets a square this far in each direction:
/// 160 px of 1280.
const REACH: i64 = 8;

type Edges = [i64; 4];

/// The area to cut out for an annotation, inside the picture. `None` when it has no place there, as
/// with a mark set from the keyboard.
///
/// Boxes, spotlights and pen strokes give their bounding box and a margin. An arrow gives the same
/// and a square around its tip, because the thing it points at is past the tip. A mark gives the
/// square around its point.
pub fn crop_area(a: &Annotation, video: &Video) -> Option<BBox> {
    let (width, height) = (i64::from(video.width), i64::from(video.height));
    let long = width.max(height);
    let boxed = |[x, y, w, h]: BBox| grow([x, y, x.saturating_add(w), y.saturating_add(h)], long / MARGIN);
    let around = |[x, y]: Point| grow([x, y, x, y], long / REACH);
    let [left, top, right, bottom] = match a {
        Annotation::Mark { at, .. } => around((*at)?),
        Annotation::Arrow { stroke, to, .. } => {
            let (line, tip) = (boxed(stroke.bbox), around(*to));
            [line[0].min(tip[0]), line[1].min(tip[1]), line[2].max(tip[2]), line[3].max(tip[3])]
        }
        Annotation::Ink { stroke, .. } | Annotation::Box { stroke } | Annotation::Spotlight { stroke, .. } => boxed(stroke.bbox),
    };
    let (left, top, right, bottom) = (left.max(0), top.max(0), right.min(width), bottom.min(height));
    (left < right && top < bottom).then(|| [left, top, right - left, bottom - top].map(|v| v as i32))
}

/// The area that covers what all of `anns` point at, for a request that has more than one drawing.
/// `None` when none of them has a place.
pub fn crop_union(anns: &[&Annotation], video: &Video) -> Option<BBox> {
    let edges = anns.iter().filter_map(|a| crop_area(a, video)).map(|[x, y, w, h]| [x, y, x + w, y + h]);
    let [left, top, right, bottom] = edges.reduce(|a, b| [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])])?;
    Some([left, top, right - left, bottom - top])
}

fn grow(edges: BBox, by: i64) -> Edges {
    let [left, top, right, bottom] = edges.map(i64::from);
    [left - by, top - by, right + by, bottom + by]
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn area(kind: &str, bbox: BBox, rest: serde_json::Value) -> Option<BBox> {
        let mut a = json!({ "kind": kind, "id": "a1", "t_start": 0, "t_end": 1, "t_cleared": null, "bbox": bbox });
        a.as_object_mut().unwrap().extend(rest.as_object().unwrap().clone());
        let video = json!({ "file": "video.mp4", "width": 1280, "height": 800, "fps": 30, "overlay": "burned" });
        crop_area(&serde_json::from_value(a).unwrap(), &serde_json::from_value(video).unwrap())
    }

    #[test]
    fn a_box_gets_a_margin_and_stays_inside_the_picture() {
        assert_eq!(area("box", [400, 300, 100, 50], json!({})), Some([336, 236, 228, 178]));
        assert_eq!(area("box", [1112, 10, 136, 52], json!({})), Some([1048, 0, 232, 126]));
        assert_eq!(area("spotlight", [-50, -50, 2000, 2000], json!({ "shape": "rect" })), Some([0, 0, 1280, 800]));
        assert_eq!(area("box", [5000, 10, 20, 20], json!({})), None, "outside the picture");
        assert_eq!(area("box", [i32::MAX, 0, i32::MAX, 10], json!({})), None);
    }

    #[test]
    fn a_stroke_gets_its_bounding_box_even_when_it_is_a_dot() {
        let ink = json!({ "style": "pen", "width": 4, "points": [[600, 400, 0]] });
        assert_eq!(area("ink", [600, 400, 0, 0], ink), Some([536, 336, 128, 128]));
    }

    #[test]
    fn an_arrow_includes_what_is_past_its_tip() {
        // From the bottom left to the top right, so the tip's square sets the top and right edges.
        let arrow = json!({ "from": [400, 600], "to": [700, 300] });
        assert_eq!(area("arrow", [400, 300, 300, 300], arrow), Some([336, 140, 524, 524]));
    }

    #[test]
    fn a_request_with_two_drawings_gets_the_area_of_both() {
        let video: Video = serde_json::from_value(json!({ "file": "video.mp4", "width": 1280, "height": 800, "fps": 30, "overlay": "burned" })).unwrap();
        let drawing = |id: &str, bbox: BBox| -> Annotation {
            serde_json::from_value(json!({ "kind": "box", "id": id, "t_start": 0, "t_end": 1, "t_cleared": null, "bbox": bbox })).unwrap()
        };
        let mark = |at: Option<Point>| -> Annotation { serde_json::from_value(json!({ "kind": "mark", "id": "m1", "t": 1, "at": at })).unwrap() };
        let (a, b) = (drawing("a1", [400, 300, 100, 50]), drawing("a2", [700, 500, 50, 50]));
        assert_eq!(crop_union(&[&a, &b], &video), Some([336, 236, 478, 378]));
        assert_eq!(crop_union(&[&a, &mark(None)], &video), crop_area(&a, &video), "a mark with no place adds nothing");
        assert_eq!(crop_union(&[&mark(None)], &video), None);
        assert_eq!(crop_union(&[], &video), None);
    }

    #[test]
    fn a_mark_needs_a_point() {
        assert_eq!(area("mark", [0; 4], json!({ "t": 1, "at": [640, 400] })), Some([480, 240, 320, 320]));
        assert_eq!(area("mark", [0; 4], json!({ "t": 1 })), None);
    }
}
