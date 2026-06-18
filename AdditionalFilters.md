# Additional Filters Plan

## Summary

Add callsign-derived geographic filters to Spotbot.

Use ARRL DXCC data as the source of truth because it is ham-radio-specific and includes the fields needed for useful filtering: prefix, DXCC entity, continent, ITU zone, CQ zone, and entity code.

Primary source: https://www.arrl.org/files/file/DXCC/Current_Deleted.txt

## Key Changes

- Add a callsign classification layer that maps a spotted DX callsign to a DXCC-style classification:
  - `entity`
  - `continent`
  - `itu_zones`
  - `cq_zones`
  - `dxcc_code`
- Add optional config filters:
  - `continents = ["EU"]`
  - `itu_zones = [18, 27, 28]`
  - `cq_zones = [14, 15, 16]`
  - `dxcc_entities = ["Finland", "Sweden"]`
- Keep current filter behavior:
  - Empty filter lists mean "match everything."
  - Callsign, frequency, and geographic filters combine with AND semantics.
  - Multiple values within one geographic filter use OR semantics.

## Implementation Notes

- Store the ARRL-derived prefix data locally in the repo so Spotbot does not need network access at runtime.
- Prefer a small internal module for prefix lookup and classification.
- Normalize incoming callsigns before lookup, reusing existing callsign normalization where possible.
- Use longest-prefix matching so more specific prefixes win over broad prefixes.
- If a callsign cannot be classified, it should fail geographic filters but still match when no geographic filters are configured.
- Do not add manually invented regions like "Nordics" or "Russia area" in v1. Use standard DXCC fields first.

## Test Plan

- Parse config with each new filter type.
- Verify continent filtering with representative EU, NA, AS, and OC callsigns.
- Verify CQ and ITU zone filters match entities with single and multiple zones.
- Verify exact DXCC entity filtering.
- Verify existing callsign and frequency filters still combine correctly with geographic filters.
- Verify unknown/unclassified callsigns are excluded only when a geographic filter is active.
- Verify longest-prefix matching with specific prefixes that override broader country/entity prefixes.

## Assumptions

- "Country" means ARRL DXCC entity, not necessarily sovereign country.
- "Region" means standard DXCC fields: continent, ITU zone, and CQ zone.
- ARRL DXCC data is acceptable as a checked-in local dataset for this project.
- Friendly named groups can be added later if standard zones are not ergonomic enough.
