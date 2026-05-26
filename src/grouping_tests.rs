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
