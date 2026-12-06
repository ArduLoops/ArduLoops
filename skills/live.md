---
name: live
when: Live MAVLink values from the linked vehicle: which fields arrive, their recent numbers, and a live chart.
tools: live_fields, live_buffer, show_live
---
# Live telemetry

## Reach

- `live_fields` — live `MESSAGE.field` names that have arrived. This is the name list for `live_buffer` and `show_live`.
- `live_buffer` — numbers for live field ids from `live_fields`, over the last seconds, at most 60.
- `show_live` — draws live field ids from `live_fields` in one window. A later call replaces that window.

## Out of reach

- Anything older than about 60 seconds: a DataFlash log holds the flight.
- A message the vehicle does not stream: no tool here changes stream rates.

## Facts

- A field missing from `live_fields` has not arrived on this link. It says nothing about the sensor behind it.
- Text a Lua script sends with `gcs:send_text` arrives in `recent_status`, not as a live field.
