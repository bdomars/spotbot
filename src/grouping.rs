use crate::spot::Spot;
use std::collections::BTreeMap;

#[derive(Debug, PartialEq, Clone)]
pub(crate) struct SpotGroup {
    pub(crate) id: u64,
    pub(crate) dx: String,
    pub(crate) first_received_at_ms: u128,
    pub(crate) last_received_at_ms: u128,
    pub(crate) spots: Vec<Spot>,
}

#[derive(Debug, PartialEq, Clone)]
pub(crate) enum GroupEvent {
    Created(SpotGroup),
    Updated(SpotGroup),
    Expired(SpotGroup),
}

pub(crate) struct SpotGrouper {
    groups: BTreeMap<String, SpotGroup>,
    timeout_ms: u128,
    next_group_id: u64,
}

impl SpotGrouper {
    pub(crate) fn new(timeout_ms: u128) -> Self {
        Self {
            groups: BTreeMap::new(),
            timeout_ms,
            next_group_id: 1,
        }
    }

    pub(crate) fn add(&mut self, spot: Spot) -> Vec<GroupEvent> {
        let mut events = self
            .expire_before(spot.received_at_ms)
            .into_iter()
            .map(GroupEvent::Expired)
            .collect::<Vec<_>>();
        let dx = spot.dx.clone();

        if let Some(group) = self.groups.get_mut(&dx) {
            group.last_received_at_ms = spot.received_at_ms;
            group.spots.push(spot);
            events.push(GroupEvent::Updated(group.clone()));
        } else {
            let group = SpotGroup::new(self.next_group_id, dx.clone(), spot);
            self.next_group_id += 1;
            self.groups.insert(dx, group.clone());
            events.push(GroupEvent::Created(group));
        }

        events
    }

    pub(crate) fn expire_before(&mut self, received_at_ms: u128) -> Vec<SpotGroup> {
        let expired_callsigns = self
            .groups
            .iter()
            .filter_map(|(dx, group)| {
                let elapsed_ms = received_at_ms.saturating_sub(group.first_received_at_ms);
                (elapsed_ms > self.timeout_ms).then(|| dx.clone())
            })
            .collect::<Vec<_>>();

        expired_callsigns
            .into_iter()
            .filter_map(|dx| self.groups.remove(&dx))
            .collect()
    }

    pub(crate) fn finish(self) -> Vec<SpotGroup> {
        self.groups.into_values().collect()
    }
}

impl SpotGroup {
    fn new(id: u64, dx: String, spot: Spot) -> Self {
        Self {
            id,
            dx,
            first_received_at_ms: spot.received_at_ms,
            last_received_at_ms: spot.received_at_ms,
            spots: vec![spot],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::DEFAULT_GROUP_TIMEOUT_MS;
    use crate::spot::parse_spot;

    #[test]
    fn expires_group_without_new_spot() {
        let spot = parse_spot(
            "DX de A-#:   14042.00  SAME           CW    16 dB  19 WPM  CQ      1513Z",
            0,
        )
        .unwrap();
        let mut groups = SpotGrouper::new(DEFAULT_GROUP_TIMEOUT_MS);

        assert!(matches!(
            groups.add(spot).as_slice(),
            [GroupEvent::Created(_)]
        ));
        assert!(groups.expire_before(300_000).is_empty());

        let expired = groups.expire_before(300_001);
        assert_eq!(expired.len(), 1);
        assert_eq!(expired[0].dx, "SAME");
    }
}
