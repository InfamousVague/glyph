//! The key order is part of the room protocol. A sealed body is tried against
//! the device's key stores by the adapter, in this order, one store at a time.
use crate::spaces::room::RoomKey;
use crate::{names, wire};

names! {
    pub enum SpaceKeyRoute { Plain, Page, Blend, Inside, Circle }
}
wire! {
    pub struct SpaceKeyScope { pub blend: bool, pub circle: Option<String>, pub web: Option<i64> }
    pub struct SpaceKeyAttempt {
        pub route: SpaceKeyRoute, pub clear: bool, pub stale: bool, pub unknown: bool, pub plain: bool,
    }
    pub struct SpaceKeyResult { pub accept: bool, pub key: RoomKey, pub missing: bool }
}
impl SpaceKeyScope {
    pub(super) fn open(&self) -> bool {
        self.web.is_some_and(|v| v > 0)
    }
    pub(super) fn shared(&self) -> bool {
        self.circle.is_some() && self.web.is_some()
    }

    pub(super) fn seal(&self, key: RoomKey) -> SpaceKeyRoute {
        use SpaceKeyRoute::*;
        if matches!(key, RoomKey::Seed | RoomKey::Page) {
            Plain
        } else if self.blend {
            Blend
        } else if self.circle.is_none() {
            Plain
        } else if key == RoomKey::Inside {
            Inside
        } else {
            Circle
        }
    }

    pub(super) fn attempts(&self) -> Vec<SpaceKeyRoute> {
        use SpaceKeyRoute::*;
        if self.blend {
            vec![Blend]
        } else if self.shared() {
            vec![Page, Inside, Circle]
        } else if self.circle.is_some() {
            vec![Circle]
        } else {
            vec![Plain]
        }
    }

    pub(super) fn opened(&self, a: SpaceKeyAttempt) -> Option<SpaceKeyResult> {
        use SpaceKeyRoute::*;
        if !a.clear && matches!(a.route, Page | Inside) {
            return None;
        }
        let key = match a.route {
            Page => RoomKey::Page,
            Blend if a.plain => RoomKey::Seed,
            Inside | Circle if self.shared() => RoomKey::Inside,
            _ => RoomKey::Space,
        };
        Some(SpaceKeyResult { key, accept: a.clear && !a.stale && (a.route != Page || self.open()), missing: !a.stale && !a.clear && a.unknown })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn old_apps_and_closed_pages() {
        use SpaceKeyRoute::*;
        let scope = SpaceKeyScope { blend: false, circle: Some("id".into()), web: Some(0) };
        assert_eq!(scope.attempts(), [Page, Inside, Circle]);
        let mut a = SpaceKeyAttempt { route: Page, clear: true, plain: false, stale: false, unknown: false };
        let result = scope.opened(a.clone()).unwrap();
        assert!(!result.accept && !result.missing);
        a.clear = false;
        assert_eq!(scope.opened(a.clone()), None);
        a.route = Inside;
        a.unknown = true;
        assert_eq!(scope.opened(a.clone()), None);
        a.route = Circle;
        assert!(scope.opened(a.clone()).unwrap().missing);
        a.clear = true;
        a.stale = true;
        let result = scope.opened(a).unwrap();
        assert_eq!(result.key, RoomKey::Inside);
        assert!(!result.accept && !result.missing);
    }
}
