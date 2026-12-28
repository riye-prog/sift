# sift

a small, fast seed finder for minecraft java 1.16.1. pick what you want near spawn, press find now, and double-click a seed to copy it. it keeps the 40 closest seeds for each kind of start and keeps improving the list for as long as it runs.

## getting it

on an apple silicon mac, grab the zip from the [releases page](https://github.com/riye-prog/sift/releases), unzip it and drag sift into applications. it isn't signed with apple, so the first time macos will refuse to open it. go to system settings, privacy & security, and press open anyway.

new updater-enabled builds require macOS 12 or later. under **Look**, you can check for updates now, turn off automatic checks, or opt in to automatic downloads and installs. the first updater-enabled release needs to be installed manually. source builds link to the releases page instead of replacing the executable.

anywhere else, build it yourself. you need rust (1.99 or so):

```
git clone https://github.com/riye-prog/sift.git
cd sift
cargo run --release
```

the finished program ends up at `target/release/sift`, and you can copy that anywhere. it should build on windows and linux too, but only macs have been tried.

the terminal can also run searches and benchmarks:

```
target/release/sift find 10
target/release/sift bench 10
cargo run --release --locked --example dimensions -- 300
```

`find` prints seeds for the default filter after that many seconds. `bench` measures all three effort levels.

the dimensions example writes csv timings in milliseconds. each trial runs one worker until it finds a shared seed, then times three separate searches (or the reverse, on alternating trials). add the last three columns for the time to find a complete separate set. the nether search uses the overworld result’s portal coordinates. the profiles use an open spawn, then a narrower pillar and node range, then a specific portal, bastion type and front pillar. the clock includes worker setup and excludes window updates and copying.

## private room seeds

choose **all dimensions** for a single world seed. the default settings skip end generation until you narrow an end filter. for separate seeds in a [ranked private room](https://wiki.mcsrranked.com/gameplay/seed), stop each search before switching modes. sift keeps each list across restarts until you press **new search** or start a search with different filters in that mode.

1. choose **overworld** and select a result. switch directly to **nether** to use that start’s coordinates divided by eight. otherwise the initial entry is 0, 0. you can edit both nether coordinates.
2. choose **ranked rng** for barters. enter the number of gold ingots and minimum item totals. tick an item for an exact count, including zero. for example, enter 32 gold, 12 pearls and 4 obsidian, and tick only obsidian for at least 12 pearls and exactly 4 obsidian. hover over a result for all item totals. copy this number into the room’s rng seed field.
3. choose **end** for diagonal zero cycles. select any combination of open, buried and overhang, front or back, and pillar heights from 76 through 103. sift calls a spawn buried when terrain reaches y52 above the platform center (100, 0), overhang when only the island-facing edge (98, 0) of those two points is covered, and open otherwise. irregular roofs can fool this two-point check.
4. set the node y range and maximum estimated flyaway y. without a linked rng seed, sift uses the high end of the ranked range (node y + 25). select a diagonal ranked rng result and tick **use selected ranked rng seed** on the end tab to use its first height roll instead. straight (1/8) routes fall outside this model. the estimate assumes a vertical approach within ten blocks of the target. actual flight depends on the dragon’s position.

the [ranked rng rules](https://wiki.mcsrranked.com/gameplay/rng) here assume ranked 6.1.1, rng base version 2, modified piglin trades starting from a fresh sequence, and a first-node reduction of 5. each ingot counts as one trade. custom room rules and other mod versions can change the results.

## what you can set

**start**
- village, ruined portal, shipwreck, desert temple or buried treasure. it takes turns between the ones you tick.
- how far it can be from spawn.
- the least iron in the blacksmith, ship, treasure or temple chests. nuggets count as a ninth. portals ignore this one.
- whether the village needs a blacksmith.
- whether the portal can be finished and lit: above ground, a lighter in the chest, enough obsidian to finish the frame, no crying obsidian in the way.

**chest loot**
- any item that can turn up in those chests, how many you want, and for enchanted things which enchantment and level. so for a looting 3 sword in a ruined portal: pick ruined portal, golden sword, looting, 3, then press add.
- everything you list for a start has to be there together. it also tells you roughly how rare that is.
- under the chest odds, **matching seeds** shows an estimated rate per second, minute, and hour, plus the average wait per match. that is not the seeds/s counter at the bottom, which counts seeds checked or ruled out.
- sift remembers search duration and match counts locally for your last 64 combinations of filters and effort. while searching, the estimate also uses the current run. with little history, sift uses simulated loot odds and the rate of matching the other settings without custom loot rules, from a past run or a short background sample. this is a prediction, not a countdown; especially rare settings may only have a rough upper rate and no reliable ETA. lists saved by older versions do not contain timing or filter data.
- adding your first item switches the search to just that kind of start. tick the others again on the start tab if you want them too.

**nether**
- how far the bastion and fortress can be, which bastion types are fine, and no basalt deltas. it's measured in the nether, from where a portal built at the start comes out.

**performance**
- low uses a quarter of your cores at low priority, so it's the one to use while you play. medium uses half, high uses all of them. the search never touches the gpu, and the whole thing takes about 100 mb of memory with the window open.

**look**
- classic is the plain old dialog window. midnight is black glass under a square moon, with the game's own stars behind it. the stars leave trails while a search runs, so you can tell roughly how long it's been going. same layout, same buttons.
- switching works right away, even in the middle of a search, and it remembers your pick.

starts and bastion types each have their own color. the tick boxes on the start and nether tabs show which is which.

in the list, click a column to sort by it, and rest the mouse on a seed to see coordinates and everything in its chests.

**saved results**. sift saves all five lists, selections and filters every five seconds while searching, when you stop and when you quit. searches reopen paused. press **find now** with the same filters to keep improving the list.

sift automatically appends new rows from the results table to `Sift Found Seeds.txt` in your home folder. each line starts with the seed and includes its details. **new search** clears the lists in the app and leaves this file alone. **save list** still writes to the separate `sift seeds.txt` file.

**copy to google sheets**. select a result and click **copy row**, then paste into an empty cell in sheets. shift-click **copy row** for the first paste to include column headings. each result uses the columns shown for that search, followed by **status**, **player** and **notes**. change `unverified` to `verified` in sheets after checking the seed, and enter the player name and notes there. sift marks the seed as text to preserve every digit. **copy seed** and double-click still copy just the number.

classic uses tahoma and midnight uses your system's own font (san francisco on a mac, segoe on windows). if they're missing you get something close. midnight's glass is drawn by the graphics card, but the window only redraws a few times a second while searching, so it doesn't slow anything down. on a really old card you get flat dark panels instead.

## why it's quick

- nearly everything depends on only the lower 48 bits of a seed, so one bad structure seed rules out 65,536 world seeds at once. that's what the seeds/s number counts: seeds checked or ruled out, not worlds generated one by one.
- it doesn't try seeds in order. it solves the random number generator for seeds that already put a bastion, fortress or start in a good spot, and skips the rest.
- the upper 16 bits only change overworld biomes. a cheap guess picks the promising ones, and the exact biome and spawn code runs last.
- it learns while running how picky to be, so half the time goes to finding candidates and half to finishing them.

## publishing a macOS update

1. on the release Mac, extract [Sparkle 2.11.1](https://github.com/sparkle-project/Sparkle/releases/tag/2.11.1) and run its `bin/generate_keys --account sift` once. keep that private key in the release Keychain (and back it up securely); keep using the same key for later releases. the script only needs the public key on its command line.
2. bump the Cargo version and update `Cargo.lock`. run the following with Python 3.11+, Xcode's command-line tools, Rust, and a new output directory outside the checkout:

   ```sh
   python3 packaging/release-macos.py --output "$HOME/sift-release" \
     --build 3 --public-key "$SIFT_PUBLIC_KEY"
   ```

   use a higher integer build number for each release (1.1.0 used build 2). optionally pass `--sparkle-archive /path/to/Sparkle-2.11.1.tar.xz` to reuse the verified upstream tarball or `--icon /path/to/Sift.icns` to include a Finder icon.
3. attach the generated zip and `appcast.xml` to the **same draft** GitHub release with tag `v<version>`, then publish it as the latest stable release. the app reads the signed `appcast.xml` from GitHub's latest release. don't edit the feed or replace the zip after signing; regenerate both instead.
