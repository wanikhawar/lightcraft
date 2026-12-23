# Sony RAW comparisons for LightCraft PR 6631

The headless LightCraft engine rendered each file at 1100 px with default settings on base 9e5b4b1848 and PR head 30b23a8966. The comparison panels show scaled copies of the sRGB renders with the engine's As Shot readings. Pixel comparisons used the original unscaled PPM output.

[Measurements and provenance](measurements.csv) records the original raw.pixls.us CC0 download URL and SHA-256 for each sample. The sample numbers in the screenshots correspond to that table. No original ARWs are included.

For SIM-8546 and SIM-8547 the test modified copies of CC0 samples 8546 and 8547. It replaced the red and blue denominators of tag 0x7039 with 1429 and 3576 for M, and 3200 and 1280 for S. The sensor pixels and full shot balance were unchanged. These deliberately inconsistent inputs test the gain calculation and DNG round trip. They cannot demonstrate color accuracy.

The edit column counts sRGB pixels changed by a custom temperature relative to that build's default. It does not compare edits across builds. Every file had matching probe and load readings, and exported DNGs reopened at the same displayed Kelvin and tint as the source on each build.

[Original comparison](https://github.com/wanikhawar/lightcraft/actions/runs/51368766440) · [Additional controls and simulations](https://github.com/wanikhawar/lightcraft/actions/runs/51377128675)

[All 23 original files, PR renders](originals.png) · [RX1R III M](rx1rm3.png) · [A7CR M](a7cr.png) · [Simulated M](sim-m.png) · [Simulated S](sim-s.png) · [Capture run](https://github.com/wanikhawar/lightcraft/actions/runs/51382766199)
