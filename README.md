# Dehaze comparisons for [LightCraft #6765](https://github.com/storytold/lightcraft/pull/6765)

The [render run](https://github.com/wanikhawar/lightcraft/actions/runs/51593247056) used [LightCraft at 6201ed7af0](https://github.com/storytold/lightcraft/tree/6201ed7af0486bc6bbaa537fc94654310e932323) with the same input and Dehaze setting for each pair. All other settings stayed at their defaults. The V28 and V30 PNGs at Dehaze 0 are byte-for-byte identical for every input.

[Measurements](measurements.txt) · [PNG checksums](SHA256SUMS)

## Individual renders

| Input | Before · V28 | After · V30 |
| --- | --- | --- |
| The Tetons and the Snake River | [+50 PNG](tetons-v28-%2B50.png) | [+50 PNG](tetons-v30-%2B50.png) |
| Library grid screenshot | [+25 PNG](grid-pd-v28-%2B25.png) | [+25 PNG](grid-pd-v30-%2B25.png) |
| Tetons screenshot | [+100 PNG](ba-tetons-v28-%2B100.png) | [+100 PNG](ba-tetons-v30-%2B100.png) |
| Morning fog | [−50 PNG](morning-fog-v28--50.png) | [−50 PNG](morning-fog-v30--50.png) |

## All six settings

Read each sheet from left to right. The top row shows **−100, −50, 0**. The bottom row shows **+25, +50, +100**. Open a sheet for a larger view.

### The Tetons and the Snake River

| Before · V28 | After · V30 |
| --- | --- |
| ![The Tetons and the Snake River, V28](tetons-v28-sheet.png) | ![The Tetons and the Snake River, V30](tetons-v30-sheet.png) |

### Earthrise

| Before · V28 | After · V30 |
| --- | --- |
| ![Earthrise, V28](earthrise-v28-sheet.png) | ![Earthrise, V30](earthrise-v30-sheet.png) |

### Library grid screenshot

| Before · V28 | After · V30 |
| --- | --- |
| ![Library grid screenshot, V28](grid-pd-v28-sheet.png) | ![Library grid screenshot, V30](grid-pd-v30-sheet.png) |

### Tetons screenshot

| Before · V28 | After · V30 |
| --- | --- |
| ![Tetons screenshot, V28](ba-tetons-v28-sheet.png) | ![Tetons screenshot, V30](ba-tetons-v30-sheet.png) |

### Morning fog

| Before · V28 | After · V30 |
| --- | --- |
| ![Morning fog, V28](morning-fog-v28-sheet.png) | ![Morning fog, V30](morning-fog-v30-sheet.png) |

### Valley haze

| Before · V28 | After · V30 |
| --- | --- |
| ![Valley haze, V28](valley-haze-v28-sheet.png) | ![Valley haze, V30](valley-haze-v30-sheet.png) |

### Hazy valley

| Before · V28 | After · V30 |
| --- | --- |
| ![Hazy valley, V28](hazy-valley-v28-sheet.png) | ![Hazy valley, V30](hazy-valley-v30-sheet.png) |

## Sources

- [The Tetons and the Snake River](https://commons.wikimedia.org/wiki/File:Adams_The_Tetons_and_the_Snake_River.jpg) by Ansel Adams, U.S. National Archives, 1942. Public domain.
- [Earthrise](https://commons.wikimedia.org/wiki/File:NASA-Apollo8-Dec24-Earthrise.jpg) by Bill Anders, NASA, Apollo 8, 1968. Public domain.
- The two [LightCraft screenshots](https://github.com/storytold/lightcraft/tree/6201ed7af0486bc6bbaa537fc94654310e932323/docs/images) are the JPEG inputs named in [#1237](https://github.com/storytold/lightcraft/issues/1237). Dehaze was applied to the entire screenshot, including the interface. See [photograph credits](https://github.com/storytold/lightcraft/blob/6201ed7af0486bc6bbaa537fc94654310e932323/assets/ATTRIBUTION.md).
- [LightCraft scenes](https://github.com/storytold/lightcraft/tree/6201ed7af0486bc6bbaa537fc94654310e932323/crates/scenes) generated the remaining inputs and the flat grey control in the measurements.
