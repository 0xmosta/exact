# @exact/maps

`exact-map` draws a platform map: MapKit (`MKMapView`) on iOS, macOS and tvOS,
the Google Maps SDK on Android, and the app's configured raster tiles on the
web (LLP 1133.021).

## Apple map style

On iOS, macOS and tvOS, `exact-map` accepts two optional MapKit style words:

- `apple.mapType`: `"standard"`, `"satellite"`, `"hybrid"`, or `"mutedStandard"`
- `apple.emphasisStyle`: `"default"` or `"muted"`

```contract
exact-map latitude=37.7946 longitude=-122.404 zoomLevel=15 apple.mapType="satellite" width="100%" height=240
```

Both words map to [`MKMapView.preferredConfiguration`](https://developer.apple.com/documentation/mapkit/mkmapview/preferredconfiguration):

- `"standard"` selects [`MKStandardMapConfiguration`](https://developer.apple.com/documentation/mapkit/mkstandardmapconfiguration) with `.default` emphasis.
- `"mutedStandard"` selects `MKStandardMapConfiguration` with `.muted` emphasis.
- An authored `apple.emphasisStyle` wins over `"mutedStandard"` (so `apple.mapType="mutedStandard" apple.emphasisStyle="default"` uses `.default`) and written alone selects `MKStandardMapConfiguration` with that emphasis.
- `"satellite"` selects [`MKImageryMapConfiguration`](https://developer.apple.com/documentation/mapkit/mkimagerymapconfiguration) and `"hybrid"` selects [`MKHybridMapConfiguration`](https://developer.apple.com/documentation/mapkit/mkhybridmapconfiguration). On both, `apple.emphasisStyle` does nothing and is not refused.
- Writing neither word never writes `preferredConfiguration`. The first authored write saves the configuration then in force, and clearing both words restores it.
- Neither word sets anything on Android or the web.

## Access hatch (`MapsModule.hatch`)

Authored style words are applied before the first `MapsModule.hatch` call and
before each subsequent hatch call after props change. Because `@exact/maps`
owns `preferredConfiguration` whenever either style word is authored,
`MapsModule.hatch` must not also set `preferredConfiguration` on a map that
writes `apple.mapType` or `apple.emphasisStyle`. On a map that writes neither
word, `MapsModule.hatch` still owns `preferredConfiguration`.

## Known differences

- **Replaced Apple provider:** A provider bound in place of `@exact/maps/apple`
  that reads neither `apple.mapType` nor `apple.emphasisStyle` leaves the map
  as if unsaid, with no build error.
- **Computed values:** A computed `apple.mapType` or `apple.emphasisStyle`
  must have an enum type whose cases are a subset of the declared cases (for
  example `state mapType: option<enum<"standard", "satellite">> = some("satellite")`),
  not a `string` slot or a conditional of bare string literals.
- **Cross-host props updates on computed changes:** When a computed Apple style
  word changes at run time, the web and Android providers receive a props update
  in which nothing they read changed and act as on any update: the web map
  redraws its markers, while Android reconciles selection only when `selected`
  or `markers` changed. A literal style word never changes at run time.
