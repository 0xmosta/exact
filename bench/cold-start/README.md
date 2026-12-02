# Cold start on Android

How long an Exact app takes from a cold launch to its first frame, compared across builds of exact2 on one phone.
The app (`app.contract`) is a first screen typical of a feed: a header with a search field, a row of tabs, cards of
text and icons, and a tab bar. It has no data to wait for, so what a cold start pays to draw it is the host's.

```sh
bench/cold-start/build.sh <exact2 checkout> main   # target/bench/cold-start/main.apk
bench/cold-start/build.sh <exact2 checkout> change
adb install -r target/bench/cold-start/main.apk && adb install -r target/bench/cold-start/change.apk
ANDROID_SERIAL=<device> bun bench/cold-start/measure.mjs 30 main change
```

`build.sh` builds a production release APK (`EXACT_UPDATE_TRUST=production`): a development build reads the dev
loop's settings while it starts, which a shipped app does not. Each build is its own package,
`dev.exact.bench.coldstart.<name>`, so the builds install side by side and alternate within one series.

`measure.mjs` compiles each build ahead of time as a store install would (`speed-profile`). Then, in each round, it
force-stops every build, goes to the home screen and launches it with `am start -W`, reading `TotalTime`: from the
launch request, through the process's start, to the first frame drawn. The builds take turns in a rotated order. It
prints each build's median and the median of its difference from the first build within a round, which cancels most
of a phone's drift. Launches vary by a few milliseconds, so compare medians of 20 rounds or more, and treat a
difference under about 2 ms as noise.
