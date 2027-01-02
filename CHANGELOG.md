# Changelog

## [0.19.2](https://github.com/momotusx/momotus/compare/v0.19.1...v0.19.2) (2027-01-02)


### Bug Fixes

* **android:** keep Home open when its hero list gets shorter ([97314cc](https://github.com/momotusx/momotus/commit/97314cc51f0a9070c50815860cf917133fe5bffc))
* **android:** open an anime from the calendar under its own kind ([58c9790](https://github.com/momotusx/momotus/commit/58c979091f4cb7d33e300023b2215985279bae2b))
* **calendar:** list an episode once a day for a show kept twice ([34f7e88](https://github.com/momotusx/momotus/commit/34f7e8836958b184bf105dfbb936c8f0e5b5eaa3))
* **calendar:** open an anime under its own kind ([2ab0625](https://github.com/momotusx/momotus/commit/2ab0625dfe96059ec96cd231a7d069f9d3573899))
* **debrid:** pick the right file and retry a service fault ([c8c981d](https://github.com/momotusx/momotus/commit/c8c981ddee6fd2a18fc4ddf45b0751222a2eaa19))
* **deck:** a film with only a release year waits for that year's end ([4a345b3](https://github.com/momotusx/momotus/commit/4a345b3645095afa8fee881e4c3e2f00cb935c7b))
* **discover:** tell two installs of one addon apart ([dd50b2f](https://github.com/momotusx/momotus/commit/dd50b2ff3bfde7f0439352efd392775595c4d9a9))
* **downloads:** free the old part before asking for room ([88842ff](https://github.com/momotusx/momotus/commit/88842ffac7db6e3bf3058366bec96a5f2f8bcbc1))
* **downloads:** take the next version when a link holds no video ([e796267](https://github.com/momotusx/momotus/commit/e796267158e7c54b5f5a3dda547555c39e4acdac))
* **import:** bring caught-up Stremio series into Next Up ([6e6c76a](https://github.com/momotusx/momotus/commit/6e6c76af07f41950d666f83d3161f89222cec983))
* **library:** let Mark as unwatched take back a finished video ([9a85f9a](https://github.com/momotusx/momotus/commit/9a85f9a617c19076c5f47d2e0d799932bd4fd0c6))
* **playback:** an error clip in place of the film tries the next source ([2860c74](https://github.com/momotusx/momotus/commit/2860c74a43230a61a9577f3fff0a0fa2e96b31cc))
* **playback:** ask after a stall only where playback may go ([5ee87b0](https://github.com/momotusx/momotus/commit/5ee87b04e9ae910641a9507f38615feacb6e6f06))
* **playback:** go on with the series after its last special ([98be7ae](https://github.com/momotusx/momotus/commit/98be7ae1109d02d9c982ae584268246cc77bb583))
* **playback:** offer only a special after a special ([0143be2](https://github.com/momotusx/momotus/commit/0143be25a712694dbd852558cde4a8b110c9da0d))
* **relay:** keep an account's device history to 1 MB ([2478a81](https://github.com/momotusx/momotus/commit/2478a81d1c5a987f2dee9ab84c61758bdc1dea95))
* **search:** find titles with a capital dotted I in a kids profile ([3dcb6f1](https://github.com/momotusx/momotus/commit/3dcb6f1c29aed8989bd5961595d79d22edbcf3a8))
* **streams:** keep an absolute episode the addon named ([39e3ba3](https://github.com/momotusx/momotus/commit/39e3ba3ec52ec522ee81ec8414576da517a44c9a))
* **streams:** list a version whose title only names its source ([2a7b3c6](https://github.com/momotusx/momotus/commit/2a7b3c60ffab57601f25d50b145ed58de71112a8))
* **subtitles:** skip vector drawings, know languages by name ([d5483f9](https://github.com/momotusx/momotus/commit/d5483f968af30d9c3fa4a235536c4a8dacd2161e))
* **web:** finish a search typed with a space at its end ([0e0ee51](https://github.com/momotusx/momotus/commit/0e0ee5104f928cb1030ea3a763fbcafe30c2091f))
* **web:** keep addon and download rows with their own entry ([b680ae5](https://github.com/momotusx/momotus/commit/b680ae5efd4ec9cf87272d9090a78c2cc6f4b516))
* **web:** keep pause and speed over a new source ([1e53b6f](https://github.com/momotusx/momotus/commit/1e53b6ff5230d645c077d1c9357947c379cbcb43))
* **web:** let first run go back from Best quality to the fast choice ([96ca7ec](https://github.com/momotusx/momotus/commit/96ca7ec5833d6721bf665a269f2235667fe87c0f))
* **web:** open a title by itself once the network is back ([8033a04](https://github.com/momotusx/momotus/commit/8033a040d5013bb3a1e1b07d0b30a176b2f5d360))
* **webos:** download a waiting update once, not at every start ([55ef709](https://github.com/momotusx/momotus/commit/55ef7095fc1f6f1476f4f678435d41ea34744ede))
* **web:** play the next source after a film that stopped on a fault ([cd75ea8](https://github.com/momotusx/momotus/commit/cd75ea8c3f575d12e2924bbb91bbc047e65c91f1))
* **web:** remove nothing at sign-out while still in the account ([8a8bc08](https://github.com/momotusx/momotus/commit/8a8bc084b67d0acebf2097cf5209a69e1cd2063f))
* **web:** say why plugins did not load and why Skip import failed ([b4b1695](https://github.com/momotusx/momotus/commit/b4b16950c97ca26b5472a317f9bd8ecb969d9f87))


### Performance Improvements

* **web:** load a hero's logo only when its page is near ([95693f2](https://github.com/momotusx/momotus/commit/95693f27a5ecd269361aeab2260bb975d634bfc0))

## [0.19.1](https://github.com/momotusx/momotus/compare/v0.19.0...v0.19.1) (2026-12-29)


### Bug Fixes

* **apple:** start a downloaded film at once ([30d148e](https://github.com/momotusx/momotus/commit/30d148ed98c740832b89a002b4fd757a2c64f408))
* **downloads:** keep every subtitle a download needs ([de42ed5](https://github.com/momotusx/momotus/commit/de42ed5d2bc69181f3c1525182e4feea5c7b8f44))
* **downloads:** look for a new version's subtitles at once ([a5e657a](https://github.com/momotusx/momotus/commit/a5e657afdae54faba5793f7f70d97224745a0f3f))

## [0.19.0](https://github.com/momotusx/momotus/compare/v0.18.3...v0.19.0) (2026-12-27)


### Features

* choose another version of a download at any time ([b37a441](https://github.com/momotusx/momotus/commit/b37a441ea49008841b260584a81a3fd74b1435ee))


### Bug Fixes

* **apple:** a missing episode shows no progress bar in its series page ([1276887](https://github.com/momotusx/momotus/commit/1276887f33113757eb953fe4a7c3cef16b8ca657))
* **downloads:** keep a replaced download's pictures and its place in a series ([24bc77d](https://github.com/momotusx/momotus/commit/24bc77d4e7342ea75de7457ab991841261274725))


### Performance Improvements

* **downloads:** run four downloads at once on a computer ([6913819](https://github.com/momotusx/momotus/commit/6913819146061583d2aaca3759031fc27b7bebfa))

## [0.18.3](https://github.com/momotusx/momotus/compare/v0.18.2...v0.18.3) (2026-12-23)


### Bug Fixes

* **android:** a cover stays whole after the phone turns ([fb4a2a7](https://github.com/momotusx/momotus/commit/fb4a2a7d42c7766de004a979be12159f542417c0))
* **core:** a stream link that redirects to plain http plays ([9658ce9](https://github.com/momotusx/momotus/commit/9658ce9525524852958b00b4d3d06f3a23972e2c))
* **core:** an Internet Archive download stays on archive.org ([0a42b1d](https://github.com/momotusx/momotus/commit/0a42b1da3cbd58c61b811ee35d1ba10323928c2d))
* show the newest Continue Watching as soon as the app opens ([c92c9c5](https://github.com/momotusx/momotus/commit/c92c9c557bb77f3d0f4991b96c9be9fb5612afdf))

## [0.18.2](https://github.com/momotusx/momotus/compare/v0.18.1...v0.18.2) (2026-12-22)


### Bug Fixes

* **android:** repeated stalls fill more before play goes on ([2733356](https://github.com/momotusx/momotus/commit/27333565cef6d8f573c52515c331d4a65f3f47e5))
* **core:** a stutter of short bursts moves to the next version ([5f8dc55](https://github.com/momotusx/momotus/commit/5f8dc557839a73050fdbab3fc09022ff0d014136))

## [0.18.1](https://github.com/momotusx/momotus/compare/v0.18.0...v0.18.1) (2026-12-22)


### Bug Fixes

* **core:** a slow torrent moves on to the next version ([410885c](https://github.com/momotusx/momotus/commit/410885cc20aed230a213aa8faedd3cbd83dbae14))

## [0.18.0](https://github.com/momotusx/momotus/compare/v0.17.1...v0.18.0) (2026-12-20)


### Features

* **android:** choose the subtitle look in Settings with previews ([45194a6](https://github.com/momotusx/momotus/commit/45194a677c9e7abd475d91a70b4b92c3a41d7562))
* **android:** Hide them foot, sample previews, upright sheets ([24775ac](https://github.com/momotusx/momotus/commit/24775acf9a1a6f28e7f38233f355f26601eabb66))
* **android:** loading deck cards while a title starts ([3c75cbe](https://github.com/momotusx/momotus/commit/3c75cbebc6d16999792ef12d1b5b4aa9b61bc8aa))
* **android:** subtitle looks drawn by Media3 with soft shadows and boxes ([9fe546d](https://github.com/momotusx/momotus/commit/9fe546dd58f9ba4caa4e25e19dc0b720469afad0))
* **android:** subtitle menu, versions panel and size filter ([d8fd521](https://github.com/momotusx/momotus/commit/d8fd5212a7c210db5219b116e18dc2b5b1c36f44))
* **apple:** subtitle looks, a look chooser and the File size switch ([cffe949](https://github.com/momotusx/momotus/commit/cffe9499c184e049eea177688aad80f79b62e6eb))
* **apple:** subtitle menu and versions panel in the player ([0e077d3](https://github.com/momotusx/momotus/commit/0e077d3b1ecbb32c08fa99c11a5eb4301004b6b7))
* **apple:** the loading deck ([ecb2571](https://github.com/momotusx/momotus/commit/ecb2571d4372956481d1336d17ae5a2eb9250ecb))
* **apple:** the loading layer per DECISION.md ([5ab8b21](https://github.com/momotusx/momotus/commit/5ab8b21e672713b75a6fe4f46313f79ca4ec5564))
* **apple:** the shared sample cue and the foot while larger are listed ([af2ca2e](https://github.com/momotusx/momotus/commit/af2ca2ef3f9d3db2a2254734dcfea9c3cbbab1cf))
* **core:** loading deck wire types and the mq-deck crate ([ea519cc](https://github.com/momotusx/momotus/commit/ea519cc65c9a6a4ef1eaa85aa681e570cc150d59))
* **core:** rotate the loading deck while a title starts ([27af550](https://github.com/momotusx/momotus/commit/27af550c6ace190814d5210774a3e1844e60e0aa))
* **core:** subtitle look, size filter and same-source subtitles ([846f21b](https://github.com/momotusx/momotus/commit/846f21bb9c43d0568bbcb6b9ed38d04b29c93a2e))
* **deck:** build facts from Wikidata and TVmaze, and turn them into cards ([e7a500d](https://github.com/momotusx/momotus/commit/e7a500d9ab3cbe30042a0c95179f35b2f1efd205))
* **relay:** serve a title's loading deck facts at /v1/deck/{id} ([1bb4137](https://github.com/momotusx/momotus/commit/1bb4137ea8ce38a48df969f2db81b507eb024f51))
* **shared:** a word for clearing the subtitle menu's search ([60988d9](https://github.com/momotusx/momotus/commit/60988d9c8bda9ce0d8a4c523fb1f07c282ad4a0a))
* **shared:** subtitle look and size filter words, wrap vectors, still ([cb50a20](https://github.com/momotusx/momotus/commit/cb50a208f9a3b73f8ccd7816e4376e130feb0646))
* **shared:** the subtitle look preview line ([c7a281c](https://github.com/momotusx/momotus/commit/c7a281cc5126b9f51d02c487dd53c599d13bfd1f))
* **shared:** words for listing larger versions ([8346308](https://github.com/momotusx/momotus/commit/83463086dc690036af1d9e0db87885405a7caea0))
* **web:** Hide them once larger versions are listed, the looks' sample line ([89ac93d](https://github.com/momotusx/momotus/commit/89ac93d0f7b01788f8449e5c09f1fc9c851566e4))
* **web:** leave larger files out, and the size filter's foot ([247ae9f](https://github.com/momotusx/momotus/commit/247ae9f99273df287a79fdcaee14833d2e7d44ab))
* **web:** loading deck cards while a title starts ([a5c0ded](https://github.com/momotusx/momotus/commit/a5c0ded1e8b90b004435bbec7e71b87cf7fa3650))
* **web:** Subtitle look chooser in Settings ([a3ef58a](https://github.com/momotusx/momotus/commit/a3ef58a2a559a7edaf07de8ac00a1fa2b3f4a136))
* **web:** subtitle menu, versions panel and looks in the player ([32b1647](https://github.com/momotusx/momotus/commit/32b16473874ca17731e8e0e2b5d46741f57e8a77))


### Bug Fixes

* **android:** a short subtitle menu scrolls as one ([90c595f](https://github.com/momotusx/momotus/commit/90c595fbe11c51bc6949e70695d101b9fd24fee9))
* **android:** a sideways phone menu keeps its foot chips on one row ([1979854](https://github.com/momotusx/momotus/commit/19798549454dda1fe0aaa108209d1d76a0be8899))
* **android:** look previews lay out in a grid, the halo read per column ([0159819](https://github.com/momotusx/momotus/commit/0159819ea0dd15300f8c47cf68ae53da5f9fec2c))
* **android:** looks in even rows, panel columns fit, menu over the bar ([1466693](https://github.com/momotusx/momotus/commit/1466693e6ecd9e9f1cbe1a4e81a2ec903b6fb247))
* **android:** menu and panel fit their screens, transport gives way ([d1eec87](https://github.com/momotusx/momotus/commit/d1eec87740229f14035e9b72574a53059193b728))
* **android:** panel chips read each row's section, clear search word ([cc5831f](https://github.com/momotusx/momotus/commit/cc5831f6251a9dcc0b2f8224fa5b85084a849385))
* **android:** phone menu opaque, no PiP over it, sheet filters wrap ([bec026e](https://github.com/momotusx/momotus/commit/bec026eea272fa9b90fa6a5c5eadc2869021bd41))
* **android:** pinned panel foot, rows by quality, search opens once ([35552d9](https://github.com/momotusx/momotus/commit/35552d9964618aefd5383ae68082e7b4f42ca0c4))
* **android:** reports name a loader's real cause, first frame said once ([c610d02](https://github.com/momotusx/momotus/commit/c610d02920aad057c1863c7a64fa4db5ed0e83c2))
* **android:** subtitle menu and versions panel review fixes ([8de2d09](https://github.com/momotusx/momotus/commit/8de2d09824f3c5d8b02850875382ea7425bf4afa))
* **android:** the menu's foot chips wrap instead of scrolling ([a74cfcc](https://github.com/momotusx/momotus/commit/a74cfccddc76314383bd0a4c9abab78365c31088))
* **android:** the phone menu stays under the transport sideways ([5410de4](https://github.com/momotusx/momotus/commit/5410de4f9aad54b94934a231b9e5ff8629a666d4))
* **android:** the TV player lets the focus into the versions panel ([77e30e4](https://github.com/momotusx/momotus/commit/77e30e4e716a86f3d31986b576cf1c4fe66118fb))
* **android:** TV bar gives way to the panel, Starts lines fit whole ([31a126b](https://github.com/momotusx/momotus/commit/31a126bbe89622e83e4ac35903f3f41e313b106c))
* **android:** versions panel ink, opacity and Starts column, size chip ([25e1217](https://github.com/momotusx/momotus/commit/25e1217676626a72ed8506e52a1c0b4fefc13ca4))
* **apple:** a fresh profile's File size shows its 10 GB cap ([470924a](https://github.com/momotusx/momotus/commit/470924a8dc23d6536f3829fc991681d11b6bd035))
* **apple:** a panel row's badges drop whole and fit an upright sheet ([42e6e74](https://github.com/momotusx/momotus/commit/42e6e74fff6b1a6a8806de6ec3f30ce67e318f45))
* **apple:** deck sizes live with the loading rules the tests build ([8e62fb4](https://github.com/momotusx/momotus/commit/8e62fb43f6e933a865338914fa3adec7f9acdb50))
* **apple:** deck text keeps a readable floor, the title view closes at the first frame ([f9a95c3](https://github.com/momotusx/momotus/commit/f9a95c356bdfecca4fb6e110f9618ba8e7dbfd2d))
* **apple:** empty quality chips dim, emptied lines name direct links ([a9e1608](https://github.com/momotusx/momotus/commit/a9e160853375bf72aca03a3118b67cc9e6ac65dc))
* **apple:** stream choice size row compiles ([8d195c9](https://github.com/momotusx/momotus/commit/8d195c9b3f76fe581ee19cb2c7902535379f36fe))
* **apple:** subtitle menu and versions panel fixes ([2fc5572](https://github.com/momotusx/momotus/commit/2fc5572cef2ec37edd893513b681f5d1a0103885))
* **apple:** the listed foot always says what Hide them hides ([acf5deb](https://github.com/momotusx/momotus/commit/acf5deb7bac69bff10c61208c9e8f9fd6eb227ef))
* **apple:** the loading layer settles a failed title, keeps its art across a remount and its Back first ([1432aa9](https://github.com/momotusx/momotus/commit/1432aa9fcd4ddd9e8414b823b7d147138344c402))
* **apple:** the look sample stays on one line, a row keeps its quality ([2bdb423](https://github.com/momotusx/momotus/commit/2bdb42368081143e45aabcd097f265787ebe72a5))
* **apple:** the menu's clear button says the shared word ([7c3c711](https://github.com/momotusx/momotus/commit/7c3c71134d27bfb1c23d256c573fd931f1c4dac6))
* **apple:** the menu's timing steps keep their signed value ([1006d05](https://github.com/momotusx/momotus/commit/1006d05232d2cd9fa77eda2b436d8a00fac59364))
* **apple:** what the first shots showed in the menu, panel and looks ([c6f8901](https://github.com/momotusx/momotus/commit/c6f8901b0f2f60179ed57a7bd5d571bbf4180861))
* **core:** every profile starts on the default subtitle look ([e2cbf25](https://github.com/momotusx/momotus/commit/e2cbf25604819e20c0bcd153010f96524b603677))
* **core:** size filter keeps the pick and pins every failover ([af05551](https://github.com/momotusx/momotus/commit/af055518c23ecb240fc4185b4d5cc215c36b4d1e))
* **core:** the size filter keeps Play's pick and counts what it adds ([98084b0](https://github.com/momotusx/momotus/commit/98084b05f2eafe94ebdedbd5d78c86f5b666f22b))
* **deck:** a cover webOS can size, and checks that wait for the card ([caeceb8](https://github.com/momotusx/momotus/commit/caeceb8339eac076e59a5af8752cef16acbf592c))
* **deck:** Incognito asks the relay nothing ([9a1ce2e](https://github.com/momotusx/momotus/commit/9a1ce2e344f267466cea80a94ece906f17852476))
* **deck:** no repeated episode card, no deck after a frame played ([b65d3cc](https://github.com/momotusx/momotus/commit/b65d3cc6a2dc8fd364e7e14340f67dd527c68f1e))
* **deck:** room between the TV time bar and the Back hint ([e7805d6](https://github.com/momotusx/momotus/commit/e7805d6662215c932288d7ffb82ade9a35111fd1))
* **deck:** year gaps from relay data never overflow ([6b8c109](https://github.com/momotusx/momotus/commit/6b8c109456e2a8641aa52a196c4453f1ae29ffe1))
* **relay:** keep complete deck facts over a worse refresh ([c7997c0](https://github.com/momotusx/momotus/commit/c7997c0eb042ea30343d0cb9a4d0e6614bb2e53a))
* **web:** a fresh profile's File size shows the 10 GB cap ([95096e0](https://github.com/momotusx/momotus/commit/95096e012ddfedd7eca7206a8bbf07574a3aee31))
* **web:** a phone held upright starts the card under the head too ([299b6b3](https://github.com/momotusx/momotus/commit/299b6b3894d10d0e59af3792b3b38b330aa88de5))
* **web:** lines center beside the menu or panel, controls never half hidden ([9e97a30](https://github.com/momotusx/momotus/commit/9e97a30ffd1996af7bdc35cce069ec2a9c2812e9))
* **web:** panel chips count every source, focus survives live updates ([f24b46a](https://github.com/momotusx/momotus/commit/f24b46a6afb7f050364051009c8773812a6e4021))
* **web:** subtitle menu and versions panel review fixes ([6c6382b](https://github.com/momotusx/momotus/commit/6c6382b36f07d3752aa751a5e646941dc8609a56))
* **web:** the deck card under the head whatever its height ([6f2ba85](https://github.com/momotusx/momotus/commit/6f2ba8542e186d49d4acd814b0c4ae1627543b2b))
* **web:** the picker's clear button says the shared clear-search word ([3150ad2](https://github.com/momotusx/momotus/commit/3150ad2a05a6990854039b0962811eb8b6436fc2))
* **web:** upright sheets keep the line in sight, samples fit small tiles ([f9883e6](https://github.com/momotusx/momotus/commit/f9883e69f9e5a3af32159c0d97300ecb9fa84a93))

## [0.17.1](https://github.com/momotusx/momotus/compare/v0.17.0...v0.17.1) (2026-12-19)


### Bug Fixes

* **core:** a playback stall is reported once ([472e4dc](https://github.com/momotusx/momotus/commit/472e4dcdc7e0e98f7478f1781f39a400377fe38d))
* **home:** continue watching plays at once ([a996908](https://github.com/momotusx/momotus/commit/a996908f4e229ce37dcdbf6d070d7958a72cd4cd))
* **web:** webOS-safe name link and held OK in the nav walk ([9f65177](https://github.com/momotusx/momotus/commit/9f6517717d4c156ddf7237052a65f8b0e2919bcd))

## [0.17.0](https://github.com/momotusx/momotus/compare/v0.16.2...v0.17.0) (2026-12-18)


### Features

* **android:** send the played audio for subtitle timing ([c1a4b51](https://github.com/momotusx/momotus/commit/c1a4b51e98e7ab3fcfb732d9ce16996e62b0ed1d))
* **apple:** progress carries the playback speed ([bb552c2](https://github.com/momotusx/momotus/commit/bb552c29aba605ed4a8bc5b095adbabff0995563))
* **apple:** speech tap sends the played audio to the subtitle timing ([d067c66](https://github.com/momotusx/momotus/commit/d067c661c0859c0582195fe0f5276d335c131e04))
* **apps:** Android and web send the playback speed with progress ([1acc77e](https://github.com/momotusx/momotus/commit/1acc77e5f1ff7846e068c19def93e4e5cacf311d))
* **core:** a late subtitle timing is rechecked at publish ([1da2ec4](https://github.com/momotusx/momotus/commit/1da2ec4e5f64c48e8539055f96e9167e52c7f381))
* **core:** audio timing core: speech timeline, scorer and speech op ([6d51f90](https://github.com/momotusx/momotus/commit/6d51f9077a8bfebdf602c3c1fa8101987228ee76))
* **core:** decide a subtitle's timing against a partial reference ([f57d50d](https://github.com/momotusx/momotus/commit/f57d50d398eb3aa6da11039e93e776e393f296a1))
* **core:** follow a growing subtitle reference, publish in a gap, withdraw ([b7ba937](https://github.com/momotusx/momotus/commit/b7ba9379fb2d34c6bf6fb20203d46ecff6ac3b05))
* **core:** listen field for the audio timing, false for now ([8deb5e9](https://github.com/momotusx/momotus/commit/8deb5e9884fdd37440ca3635255f818a40eb3719))
* **core:** MP4 tx3g text tracks as a subtitle timing reference ([ea860f1](https://github.com/momotusx/momotus/commit/ea860f15f08632e380bf32a7cdb594e9afaddc8b))
* **core:** only PGS and DVB shows count in streamed blocks ([c058bd9](https://github.com/momotusx/momotus/commit/c058bd974785011836d469b63fc63cda264b272b))
* **core:** PGS and DVB shows from streamed blocks apply ([fb13f3d](https://github.com/momotusx/momotus/commit/fb13f3dc022ae20f06332b794fcd1f0a70fb24f4))
* **core:** picture and hash majority subtitle references ([4564094](https://github.com/momotusx/momotus/commit/456409404ad3e5666e48691a8b1985cdd2e42feb))
* **core:** read subtitle block times from served Matroska bytes ([acd52cf](https://github.com/momotusx/momotus/commit/acd52cf8b66a1f22835d0101a7afa427188ad518))
* **core:** subtitles are timed against an Anchor reference ([f93a6fa](https://github.com/momotusx/momotus/commit/f93a6fa99b9d679161abc4afb5845d8dd0540feb))
* **core:** the gap clock runs at the rate the player says it plays ([05988a1](https://github.com/momotusx/momotus/commit/05988a1c26adee7ba7a8f3ef49e967ed925991ca))
* **core:** the played audio feeds the subtitle reference, in shadow ([044342c](https://github.com/momotusx/momotus/commit/044342c95f8e1c0ce769a389bdf6b6140e4278b6))
* **core:** time subtitles against blocks read from the served bytes ([6f362dd](https://github.com/momotusx/momotus/commit/6f362ddc5a6b8c68ce6d48a6b39881975b7f22c9))
* **core:** VobSub picture references apply, PGS and DVB stay in shadow ([9545a51](https://github.com/momotusx/momotus/commit/9545a51977475677479b6ed1568421987ded33ab))
* **web:** speech tap sends the played audio to the subtitle timing ([4dd162a](https://github.com/momotusx/momotus/commit/4dd162a587d50ddb3b83168bc473b127311aafac))


### Bug Fixes

* **android:** speech commands are dropped while the view has no subscription ([dca14ce](https://github.com/momotusx/momotus/commit/dca14ce0cf553268d646e125e73e2d4ddca66dd1))
* **android:** the one-time unavailable waits for the subscription ([1bbdae9](https://github.com/momotusx/momotus/commit/1bbdae973e2f4087ee58cedffee2262e82ea7484))
* **android:** the speech tap drops a stale reason and says when it broke ([d7450fb](https://github.com/momotusx/momotus/commit/d7450fb2b8c47fe9051ffb6110368aae1182fd17))
* **android:** the speech tap restarts its epoch on a drop and survives ([e5c6ed6](https://github.com/momotusx/momotus/commit/e5c6ed663b66d37ee1ce4fbde6c83b5ad3844347))
* **apple:** native speech stamps use the playhead clock's own mapping ([3687331](https://github.com/momotusx/momotus/commit/3687331eb19bdb45d8c40886e22d47f8449b6cc9))
* **apple:** no speech tap while the core's audio is in shadow ([de5d887](https://github.com/momotusx/momotus/commit/de5d887416cd6d764e4760577d8d993d9b3350b8))
* **apple:** the second engine's speech taps no software path and follows the display axis ([b2a8e30](https://github.com/momotusx/momotus/commit/b2a8e307efb2e351301bcab16d7da4b677fdb34e))
* **apple:** the speech drift check counts from the epoch's first stamp ([4d35758](https://github.com/momotusx/momotus/commit/4d3575801423d38fb1c7b2d763687db03fa8f766))
* **apple:** the speech ring holds seconds of small tap callbacks ([701de1e](https://github.com/momotusx/momotus/commit/701de1e2567d1fee0b931941134dc71190f3f968))
* **apple:** the subtitle timing taps an item only while the core listens ([a8aa531](https://github.com/momotusx/momotus/commit/a8aa531a8e0d5953043325ade5cdc298a7205397))
* **apps:** every speech tap resamples exactly as ffmpeg does ([3ed29c5](https://github.com/momotusx/momotus/commit/3ed29c5fd7b6d69b1951eea26f262b1f9ae6c563))
* **bridge:** an overflow report names its view and why ([c6a0364](https://github.com/momotusx/momotus/commit/c6a036407b75a7fb1e34b01f7f13cf174d4e8d47))
* **bridge:** speech op refuses oversized pcm before decoding it ([83e5983](https://github.com/momotusx/momotus/commit/83e5983fa0319c1673a8f65b2a1a8eeb601dce0e))
* **core:** a commit holds its growing source only while its line shows ([b9a9094](https://github.com/momotusx/momotus/commit/b9a90949e44fa3e7e556a8a0925b956a64351951))
* **core:** a contradiction cancels a fix still waiting for its gap ([74e50f5](https://github.com/momotusx/momotus/commit/74e50f5ed90ac4dc3ac2fcf62bc386af31cd69f0))
* **core:** a dropped streamed source never replaces the reference ([9e00e6d](https://github.com/momotusx/momotus/commit/9e00e6d3f7a066fb207bb07d8d0992ba22690b99))
* **core:** a fix for a line not yet drawn applies at once, a dense one after 30 s of play ([52d458f](https://github.com/momotusx/momotus/commit/52d458f4a37b8e09147db268dec8d137ae6779d6))
* **core:** a growing reference's verdict line names its source ([698d95b](https://github.com/momotusx/momotus/commit/698d95bf79da66cc417c699a025132a31ef5b58f))
* **core:** a late reference waits for a gap, after the evidence ([4c9885b](https://github.com/momotusx/momotus/commit/4c9885b36ba101d60b924d2c6045d038b9c66ff8))
* **core:** a late subtitle change waits for a gap in what is drawn ([87c9295](https://github.com/momotusx/momotus/commit/87c929512b255be7ec9f8759e186c590ec68fdf2))
* **core:** a new gen restarts an audio scorer run in flight ([1c54c78](https://github.com/momotusx/momotus/commit/1c54c780852f39673deab32fda5fe03531be05c0))
* **core:** a short skip while playing gives the subtitle playhead no rate ([e506746](https://github.com/momotusx/momotus/commit/e506746f83eac3478f9a32c8f02e0b4b54a919a6))
* **core:** a skip after a skip gives the subtitle playhead no rate ([c7c012b](https://github.com/momotusx/momotus/commit/c7c012b59cd84866da3c28150d3d2d4390ef0da6))
* **core:** a stall holds the subtitle playhead ([686a1ec](https://github.com/momotusx/momotus/commit/686a1ec20b3ffb5b501032f1b0d633747ae27b9a))
* **core:** a tap that hears audio starts the source with its own clocks ([73b59bf](https://github.com/momotusx/momotus/commit/73b59bfb0e1f7bc42ef67eb4bcaa16a3450e71c5))
* **core:** a track with unread boxes is no MP4 text reference ([4c7162b](https://github.com/momotusx/momotus/commit/4c7162bf53ceee28dd5ab4247fa793f7267726cf))
* **core:** audio keeps decision 3's playing-time limits and per-track stops ([24dadd8](https://github.com/momotusx/momotus/commit/24dadd8e739d21fe5f3f5394bfdaaf1dbcbea5b7))
* **core:** audio maps compared on their common support ([0bccd92](https://github.com/momotusx/momotus/commit/0bccd92e5ae447e854905bea575d6e0df9fa22fa))
* **core:** hash rows group into sources pairwise and count every row ([2bdf68c](https://github.com/momotusx/momotus/commit/2bdf68cf962466fc91c034e304d9cb5e0ca2750d))
* **core:** speech clock counts samples in u64, unavailable logs plain words ([b13313d](https://github.com/momotusx/momotus/commit/b13313d0dcdd39d4b27f760fe0acdebd984c5b04))
* **core:** streamed blocks count after the head and rebuild boundedly ([600dd6a](https://github.com/momotusx/momotus/commit/600dd6a0fc408aece1cc6073fa22c7f6a5a682b3))
* **core:** streamed windows ten minutes apart count from their first lines ([a3e7e4f](https://github.com/momotusx/momotus/commit/a3e7e4fc819b3d657bc384efa8c64b7cdc3873e1))
* **core:** the audio line keeps listening through untappable tracks ([2fed489](https://github.com/momotusx/momotus/commit/2fed489f005bcbb55a3bd1f95e8d479fee55af36))
* **core:** the MKV reader bounds what it retains and joins fragments ([4d55923](https://github.com/momotusx/momotus/commit/4d559230080ceda510186b3d190c18ad6f7a94ad))
* **core:** the streamed MKV reader holds and parses a bounded amount ([88c7211](https://github.com/momotusx/momotus/commit/88c72117daa9df763dda26f9fe882affd8d7a9da))
* **core:** the streamed reader counts bytes read once and asks rarely ([327d261](https://github.com/momotusx/momotus/commit/327d2618a91aa43fc1f84c731c9a279e01c94a6b))
* **core:** the streamed source publishes what it read before it hands over ([53bafa7](https://github.com/momotusx/momotus/commit/53bafa770fc355006cebb3c8a5473eb7a3b4feb3))
* **media:** an mp4 text track with unread boxes cannot prove it has no edits ([ae44ee4](https://github.com/momotusx/momotus/commit/ae44ee470a6c33c3e1d0c00083d1097694990448))
* **media:** MP4 text reference refuses an unread edit list and caps samples on 32-bit ([b83503d](https://github.com/momotusx/momotus/commit/b83503ddc5862046c67777b10691239a7146419b))
* **media:** streamed clusters count only for bytes read after the head ([0e56721](https://github.com/momotusx/momotus/commit/0e56721cc097eedc934ed7f725556baecceceac2))
* **media:** stts sample cap checked on the counts before allocating ([c58cad3](https://github.com/momotusx/momotus/commit/c58cad3194d19fb2882fe729a7bc941d467f2fcb))
* **media:** the MKV reader joins Void-separated clusters of a resumed play ([d82b0ba](https://github.com/momotusx/momotus/commit/d82b0bac5392154545198a5bce70caa65b43251e))
* **runtime:** a failover ends the old source's listening and speech ([7458c8b](https://github.com/momotusx/momotus/commit/7458c8b33d4b77ace9093da7ec0ae1520b55aefc))
* **web:** the speech tap listens only on a graph a Sound choice made ([85a86c6](https://github.com/momotusx/momotus/commit/85a86c69a5caca2afe6fcd76ffec38ebe64099ee))
* **web:** the speech tap stops cleanly, skips seeks and allows a busy page ([3288831](https://github.com/momotusx/momotus/commit/32888313e479a115b768b73c1a7ace4a2247ed37))


### Performance Improvements

* **core:** a late subtitle change waits on the playhead while paused ([3df5dff](https://github.com/momotusx/momotus/commit/3df5dff7aa9b3620630fcf1b65e3e65bf7206752))
* **core:** the audio scorer copies only the frames it heard ([07c7255](https://github.com/momotusx/momotus/commit/07c725527b748e3e9b856eff9c4971382f9442e1))
* **core:** the audio scorer holds only the frames it heard ([5cf5da9](https://github.com/momotusx/momotus/commit/5cf5da960753e46177632952334c406d48917b16))
* **core:** the streamed limits read the parser's running observed time ([a7d741c](https://github.com/momotusx/momotus/commit/a7d741cef116098363a995d09dec4b1b62917186))
* **core:** the streamed reader holds merged spans, not every cluster ([193d73e](https://github.com/momotusx/momotus/commit/193d73e40a7e485757834511c92ee146e509abb9))
* **core:** the streamed reader stops on bytes with no Matroska head ([d2e7115](https://github.com/momotusx/momotus/commit/d2e7115c18fb75bb285316e499e531f1c52c3f52))

## [0.16.2](https://github.com/momotusx/momotus/compare/v0.16.1...v0.16.2) (2026-12-17)


### Bug Fixes

* **engine:** a taken saved DHT port no longer stops torrents ([e1950a2](https://github.com/momotusx/momotus/commit/e1950a2681782ae856b7fc5724d46f2b231a8b0b))

## [0.16.1](https://github.com/momotusx/momotus/compare/v0.16.0...v0.16.1) (2026-12-17)


### Bug Fixes

* **android:** a container no extractor knows moves on to the next version ([072129f](https://github.com/momotusx/momotus/commit/072129fe5605abdb22802cbad649abcda286e083))
* **core:** a link that did not open says why, and a web page never plays ([d39eef8](https://github.com/momotusx/momotus/commit/d39eef8b099fe9de2429bba3353fef98bf505943))

## [0.16.0](https://github.com/momotusx/momotus/compare/v0.15.4...v0.16.0) (2026-12-16)


### Features

* **android:** a decode report names the bit depth and the decoder kind ([482a3b9](https://github.com/momotusx/momotus/commit/482a3b9c6c25cf671220976bdaf8ef6d77216c89))
* **core:** a link that did not open says why in the report ([75a2b15](https://github.com/momotusx/momotus/commit/75a2b15adf951cd9f061bf1b983dc5e4ba8dd2d7))
* **core:** a torrent report says where its start died and how its swarm did ([8910e86](https://github.com/momotusx/momotus/commit/8910e86d4daf1b67bf2a046372b851fb65f5d988))


### Bug Fixes

* **android:** a vendor software decoder reads as software ([bbea9d8](https://github.com/momotusx/momotus/commit/bbea9d8f03a0fab5c592cf0b195562dbaf2cb751))
* **android:** the device says whether it decodes ten bit H.264 ([054814c](https://github.com/momotusx/momotus/commit/054814ceef1272c2f15a482b727bc6ba5a90a358))
* **core:** a failed start never waits on a diagnostic, and an empty swarm is still noted ([9c0eba3](https://github.com/momotusx/momotus/commit/9c0eba392f1935847de46ebf7b33f64495952c8f))
* **core:** a stutter's stall report gives the whole episode ([8377fab](https://github.com/momotusx/momotus/commit/8377fabbcf2341dc4d2c2d4e8f5a02d547b792db))
* **core:** a torrent start that ends at once says which step ([17af4af](https://github.com/momotusx/momotus/commit/17af4af3e40a3ed0b60fb7c7448b9372aac4422e))
* **relay:** a second report run on one day keeps the first page ([a4d4b2c](https://github.com/momotusx/momotus/commit/a4d4b2ce096865cd9db715908332f355aa625aec))
* **relay:** an empty nightly page is replaced like a failed one ([c867ac2](https://github.com/momotusx/momotus/commit/c867ac2f88842a90b7aa57cc1065904dc6884ff8))

## [0.15.4](https://github.com/momotusx/momotus/compare/v0.15.3...v0.15.4) (2026-12-15)


### Bug Fixes

* **engine:** a pause during a torrent's file check holds ([f3a73ea](https://github.com/momotusx/momotus/commit/f3a73ea02f2912c25449877f48709af720e2e9aa))
* **webos:** an oversized message before the token closes with 1009 ([8d35b12](https://github.com/momotusx/momotus/commit/8d35b1293f8cb401affe7b02b0af44a4b2d4de23))

## [0.15.3](https://github.com/momotusx/momotus/compare/v0.15.2...v0.15.3) (2026-12-15)


### Bug Fixes

* **android:** an email sign-in failure shows only once Try again works ([41732a8](https://github.com/momotusx/momotus/commit/41732a8a84cfadec082e953d1cbcec8ce1858c72))
* **core:** a build without the TurkceAltyazi default no longer panics ([857c700](https://github.com/momotusx/momotus/commit/857c700b1da15ffaf267ceacdc831f7135aa97d5))

## [0.15.2](https://github.com/momotusx/momotus/compare/v0.15.1...v0.15.2) (2026-12-14)


### Bug Fixes

* **android:** a player error's cause keeps its class name in release ([300259f](https://github.com/momotusx/momotus/commit/300259fe9e76172936196812cacbcfed230d9e7e))

## [0.15.1](https://github.com/momotusx/momotus/compare/v0.15.0...v0.15.1) (2026-12-13)


### Bug Fixes

* **android:** a deleted account says why before it is forgotten ([66b0920](https://github.com/momotusx/momotus/commit/66b09205d28be73c79b8d1e692fa2a1b3e790d48))
* **android:** a subscribe's handover is decided once ([4504042](https://github.com/momotusx/momotus/commit/450404249957e1bf7065c0d03698b8ceca400806))
* **android:** an email code's failure is written in one snapshot ([611a40e](https://github.com/momotusx/momotus/commit/611a40ecd5bd705f3c2a490e7b995af341fb773b))
* **android:** core batches are written on the main thread ([be715a7](https://github.com/momotusx/momotus/commit/be715a793dd84702c5ac4cd334665ea88a23c899))
* **reports:** a play that failed with nothing tried says why ([4a7c348](https://github.com/momotusx/momotus/commit/4a7c34832819d68490b3a113575986c8bcf473ce))

## [0.15.0](https://github.com/momotusx/momotus/compare/v0.14.1...v0.15.0) (2026-12-13)


### Features

* **reports:** playback session and timeline in error reports ([a8ad5a0](https://github.com/momotusx/momotus/commit/a8ad5a09be5bd7bfbe43cc7e48dd7b1ad00c38a3))


### Bug Fixes

* Settings &gt; Account on the phone opens the Account page itself ([bb8eb98](https://github.com/momotusx/momotus/commit/bb8eb98f2e2e6e7ee39abb83f52cba26dad378fd))

## [0.14.1](https://github.com/momotusx/momotus/compare/v0.14.0...v0.14.1) (2026-12-13)


### Bug Fixes

* reopen a source that dropped mid-play before trying another ([fd931db](https://github.com/momotusx/momotus/commit/fd931db28dcecc7cd3295645145efd264f273d28))
* the recovery kit nudge leaves Home for the Account page ([9b102a8](https://github.com/momotusx/momotus/commit/9b102a82b12e434280d028ca7322cb0724234c4a))

## [0.14.0](https://github.com/momotusx/momotus/compare/v0.13.0...v0.14.0) (2026-12-11)


### Features

* hold the picture to play faster on phones ([1178d5e](https://github.com/momotusx/momotus/commit/1178d5e648eb980200e8e909f4d1897012d1e664))


### Bug Fixes

* a hold never follows a wandered touch, an edge band or a first tap ([9dc7f7a](https://github.com/momotusx/momotus/commit/9dc7f7a3265038ca1959072e69a61bcb58e74718))

## [0.13.0](https://github.com/momotusx/momotus/compare/v0.12.0...v0.13.0) (2026-12-09)


### Features

* full-screen trailer looks like a native player ([c81e43d](https://github.com/momotusx/momotus/commit/c81e43da52d649ffe48f0538972cbbb7366e825d))

## [0.12.0](https://github.com/momotusx/momotus/compare/v0.11.2...v0.12.0) (2026-12-09)


### Features

* **player:** time addon subtitles to the video automatically ([3503e36](https://github.com/momotusx/momotus/commit/3503e365f0a9d7c144372c9e614ff94f9ea42be1))

## [0.11.2](https://github.com/momotusx/momotus/compare/v0.11.1...v0.11.2) (2026-12-07)


### Bug Fixes

* **engine:** dial remembered peers on re-entry, low-RAM class from MemTotal ([950c9af](https://github.com/momotusx/momotus/commit/950c9af2eb5ede6b6dba0955fa3c06dcd27deaff))
* **engine:** remember only dialable peers, merge the list, 1.5 GiB low-RAM cut ([06c8bf0](https://github.com/momotusx/momotus/commit/06c8bf0fc419513fdb63b2cb75e3b43ce60cec68))

## [0.11.1](https://github.com/momotusx/momotus/compare/v0.11.0...v0.11.1) (2026-12-06)


### Bug Fixes

* **plugins:** defaults move to mhr-1453 and Justelemir ([e45d79c](https://github.com/momotusx/momotus/commit/e45d79c49baaeed4c2c5d886ac0337fa1cbcf966))

## [0.11.0](https://github.com/momotusx/momotus/compare/v0.10.0...v0.11.0) (2026-12-06)


### Features

* per-device sound leveling and speaker layout ([69106c5](https://github.com/momotusx/momotus/commit/69106c5e38ca5303f21268943418c9c570578a8e))

## [0.10.0](https://github.com/momotusx/momotus/compare/v0.9.0...v0.10.0) (2026-12-06)


### Features

* **playback:** block store on, live MB and speed for links ([a73a7b3](https://github.com/momotusx/momotus/commit/a73a7b3c97fa13d12d506ebdbaf61270dc607ed6))
* **server:** keep what a link playback read on disk ([8d5b54d](https://github.com/momotusx/momotus/commit/8d5b54d8c2da4eb1cfe0f74983b61ccb0adefcf9))


### Bug Fixes

* **apple:** keep the stream cache folder out of backups ([fc0702b](https://github.com/momotusx/momotus/commit/fc0702bd26a4d1c62fc96be3ea5084fb69b5e3a9))
* **server:** the store test waits for the writer, not a guess ([345f932](https://github.com/momotusx/momotus/commit/345f93257448b927ec543bb5e6a337498dfc0f4b))
* **webos:** the block store and open_kept are native only ([0db8f2e](https://github.com/momotusx/momotus/commit/0db8f2ee4c292a70f75144a5821bce7265f4ae13))

## [0.9.0](https://github.com/momotusx/momotus/compare/v0.8.0...v0.9.0) (2026-12-05)


### Features

* **playback:** honest start progress with live MB and speed ([309e8db](https://github.com/momotusx/momotus/commit/309e8db4414fbf49bd9ed918f40c17a5415319a1))
* **reports:** report every playback drop with its cause ([208b95e](https://github.com/momotusx/momotus/commit/208b95e912c76d5b116785811714dd470b38696b))
* **versions:** mark the best pick in the list and list every source ([2e812ef](https://github.com/momotusx/momotus/commit/2e812ef99ead2f98487b55fe056735e0f21e9504))


### Bug Fixes

* **reports:** Android build fixes for the drop reports ([532545a](https://github.com/momotusx/momotus/commit/532545af91105cbe01eef432a9ff3e619fa0a19e))
* **tv:** the title actions wrap instead of squeezing Versions out beside Resume ([389de7a](https://github.com/momotusx/momotus/commit/389de7aac69e520e193e221bfcb07a73dc5fc160))
* **versions:** the best-pick chip no longer shares the card's class ([c392695](https://github.com/momotusx/momotus/commit/c392695bcbcfe8a708899844ce97d54f3412b034))

## [0.8.0](https://github.com/momotusx/momotus/compare/v0.7.0...v0.8.0) (2026-12-03)


### Features

* **android:** ask the core to get Continue Watching and resumes ready ([2d6d45b](https://github.com/momotusx/momotus/commit/2d6d45bdd0787c67b89967f4823ca66c3a75cc99))
* **android:** open the next episode's versions when a play is ready ([2de4f1a](https://github.com/momotusx/momotus/commit/2de4f1a36e9b2de21e7f22df2bd960cc44bf4740))
* **apple:** ask the core to get Continue Watching and resumes ready ([558d0c7](https://github.com/momotusx/momotus/commit/558d0c74e37f281b09a22153730bbbcbcc2d4a1a))
* **apple:** open the next episode's versions when a play is ready ([fdd77bc](https://github.com/momotusx/momotus/commit/fdd77bc67dc32d9baef1d0980ca2d9da4d05ab19))
* **engine:** idle adds from known details only, file choice with no budget round ([f828777](https://github.com/momotusx/momotus/commit/f82877726245de9d46fe9e339c7bf8b124a8274f))
* **engine:** idle pause and verified bytes ahead of a position ([946f32e](https://github.com/momotusx/momotus/commit/946f32e8e5e6977c9fc107f397fd8fc486d100c3))
* **runtime:** get a played title's resume ready while the device is idle ([a9926fa](https://github.com/momotusx/momotus/commit/a9926fa5b0b9336976c4f280d598dd1a467b49d8))
* **web:** ask the core to get Continue Watching and resumes ready ([4621d1d](https://github.com/momotusx/momotus/commit/4621d1d9ddc35b426179fd376f2da2be1147b61d))
* **web:** open the next episode's versions when a play is ready ([e5879b4](https://github.com/momotusx/momotus/commit/e5879b4f21ac0721aee95daf7d1bf42ab1744dff))
* **web:** subtitle strip along the foot with quick file swap ([2f3f490](https://github.com/momotusx/momotus/commit/2f3f490152c7600bafb84828987ea28db83cf4d8))
* **web:** subtitle strip built for the remote's D-pad ([8076254](https://github.com/momotusx/momotus/commit/80762541dfc3700d0afb826704843afed5f19922))


### Bug Fixes

* **android:** a held Back in the TV player stops at hidden controls ([056b3c0](https://github.com/momotusx/momotus/commit/056b3c0e252e37bda1be17521b8eba9e0d72beaf))
* **android:** a held seek step stays within a tenth of the video ([aeb718c](https://github.com/momotusx/momotus/commit/aeb718ce4a2c62f76c42418a933a2c22ff7584ed))
* **android:** a wrong PIN on TV puts the remote back on the keypad ([171603c](https://github.com/momotusx/momotus/commit/171603c5d2d249a6d6bf705d1edf68bfaf59a83b))
* **android:** Discover keeps the focused tile and its caption in view ([f0fe8a5](https://github.com/momotusx/momotus/commit/f0fe8a53f9b21bef37e84a91f64471a2ca2d624c))
* **android:** hand the held next episode versions over without leaks ([f3ba235](https://github.com/momotusx/momotus/commit/f3ba235c4ee722b2ab36bf7151d49bcddb5c9571))
* **android:** Search, Library and Calendar keep their place on TV ([cdd98a0](https://github.com/momotusx/momotus/commit/cdd98a052361c2954e7378a66df1fca2b06f8324))
* **android:** Settings on TV returns to the row that opened a page ([94ef29a](https://github.com/momotusx/momotus/commit/94ef29a73affcd108d7ce986afbae64fee9fb620))
* **android:** sign-out on TV and Debrid Disconnect ask first ([018c143](https://github.com/momotusx/momotus/commit/018c14384cd790362aab145b683d0424d7741430))
* **android:** Stop syncing and Disconnect say what they remove ([d4d0a89](https://github.com/momotusx/momotus/commit/d4d0a893f33ed33191d2261cfda75a96245dcca7))
* **android:** the return focus reads the screen's readiness with snapshotValues ([86a8ef3](https://github.com/momotusx/momotus/commit/86a8ef3090925e4b8eb749a0580bf437c053c4e5))
* **android:** TV focus memory forgets other profiles and waits for data ([51d1320](https://github.com/momotusx/momotus/commit/51d132028b5199e0dde3f90b5771300c1cca92b6))
* **android:** TV focus stays put on language removal and a new profile ([44e08e5](https://github.com/momotusx/momotus/commit/44e08e58f45ee6e075532c2c095d2b5ad43ad129))
* **android:** TV Settings returns only to rows that open a page ([10e1e45](https://github.com/momotusx/momotus/commit/10e1e45c78db5b714e213bfc42c7f21da30c18dd))
* **android:** TV text fields: show the debrid key, OK reopens, Clear ([f66bb66](https://github.com/momotusx/momotus/commit/f66bb667e082d40362d6c820cb3801dbdd73de85))
* **apple:** next episode hold compiles in tests and never reopens ([40c7c71](https://github.com/momotusx/momotus/commit/40c7c715479c3273452876fc2db937e3dc854569))
* **apple:** send the prepare ask from the main actor ([9e971b7](https://github.com/momotusx/momotus/commit/9e971b7eeed09206a68510fcb9373a865b79ee66))
* **apple:** the test target builds the prepare helper ([4433726](https://github.com/momotusx/momotus/commit/4433726dedda0e07bab9c52dae007f2944756e39))
* **apps:** ask the core to get each target ready once ([b99b264](https://github.com/momotusx/momotus/commit/b99b26427e221ba3ad568126003324ee56a19418))
* **apps:** leave repeated prepare asks to the core ([5c151aa](https://github.com/momotusx/momotus/commit/5c151aa39bcea5991a2874d3c8674922b905f433))
* **runtime:** a title page renders one at a time ([a85a612](https://github.com/momotusx/momotus/commit/a85a6123e86572400ba3507291ac4983b0a46784))
* **runtime:** a title render reads its source and the Failed state under its lock ([685391f](https://github.com/momotusx/momotus/commit/685391ff1fe435129a93d19492421d2b01874450))
* **runtime:** closed playbacks leave the prepare lane though it never looked ([9ca0ea9](https://github.com/momotusx/momotus/commit/9ca0ea9f5c79f785950cc94cbea4785f587f5505))
* **runtime:** the prepare gate builds only with the engine ([7b8067b](https://github.com/momotusx/momotus/commit/7b8067b7ec3a9a3325c0dc9cfff4714fdedf8b11))
* **runtime:** the prepare lane reads what Play reads, backs off and yields for good ([be3a7ea](https://github.com/momotusx/momotus/commit/be3a7ea04f02e61a4dbe7ca2f664977c35b43a36))
* **web:** a held OK presses once, never down a list of confirms ([88b565e](https://github.com/momotusx/momotus/commit/88b565e65cb16e0d6e56b7131f138955a209f86a))
* **web:** a sliding hero page still counts as in the column above a row ([5767a8d](https://github.com/momotusx/momotus/commit/5767a8dd492a2f97f43155fbe77b6c26d9b1bfa6))
* **web:** a title's first focus on TV waits for Play's state ([b7ffbf7](https://github.com/momotusx/momotus/commit/b7ffbf786bc025c1fb97612db844773b39849105))
* **web:** an addon's armed Remove keeps its row on one line on TV ([1a5db56](https://github.com/momotusx/momotus/commit/1a5db5692a96d7aac3086eecb792af0b6b674ecc))
* **web:** Home keeps its page children off webOS ([1f788bc](https://github.com/momotusx/momotus/commit/1f788bccec3f5ead231c8cdcd60910794105789b))
* **web:** Left and Right on TV never leave the page for the bar ([d2ef3f6](https://github.com/momotusx/momotus/commit/d2ef3f6cf0db11d2e2e91e2fd93883f0fb015744))
* **web:** moving into a row lands on its first or checked member ([f1ddd18](https://github.com/momotusx/momotus/commit/f1ddd18079b5475508718911b39f0adc4d6d0647))
* **web:** nothing plays or moves on under the Versions layer ([5fe2096](https://github.com/momotusx/momotus/commit/5fe209675e3aac817f071b568fba9b092e3537a9))
* **web:** OK on the shown Search tab goes into Search ([f0f2497](https://github.com/momotusx/momotus/commit/f0f2497ad4ecdd2cb3af729cfebae703ddb04f23))
* **web:** one webOS import on Home ([b3d2545](https://github.com/momotusx/momotus/commit/b3d254575ba6756be84dc7b25cfb22a67eb5dc7e))
* **webos:** a near row joins within 150 ms and is watched further ahead ([786fd9f](https://github.com/momotusx/momotus/commit/786fd9f2c2dde036fa79839a0bc6898cc0899ed4))
* **webos:** a slide stays inside the joined rows and yields to the pointer ([1d0e695](https://github.com/momotusx/momotus/commit/1d0e695140253e56bc00c07ca079326d0b7e52c3))
* **web:** release the held next episode versions when the play ends ([cf52378](https://github.com/momotusx/momotus/commit/cf5237861ac19e0f7b3b88cd9caa6c0f431120f6))
* **web:** subtitle strip contrast, phone height and one polite line ([f2d54be](https://github.com/momotusx/momotus/commit/f2d54beeb31d46bbabc16f0b80e4adccd8518965))
* **web:** subtitle strip keeps the viewer's pick and closes with its bar ([9f9f24f](https://github.com/momotusx/momotus/commit/9f9f24fc97027166ee3bf0f89f41a317fea4882d))
* **web:** the drawn keys name every key, type capitals and reach results ([a8919b8](https://github.com/momotusx/momotus/commit/a8919b8b663688784a940f8eb0c3486ee2bf90c4))
* **web:** the strip shows the language a pick in All languages turned on ([2861a5b](https://github.com/momotusx/momotus/commit/2861a5ba7c0e631d7da4e13fe75fcb7076b9dbfd))
* **web:** the strip takes its first focus before the next key ([856f18e](https://github.com/momotusx/momotus/commit/856f18e5267c7f120b32f4cc225f7b778abf60ea))
* **web:** the strip's first focus never undoes a move made inside it ([d83fbf3](https://github.com/momotusx/momotus/commit/d83fbf345d27b1a43891dce58b5097336b8c0665))
* **web:** the Versions layer gives the focus back to what opened it ([cf15a0c](https://github.com/momotusx/momotus/commit/cf15a0c95905815285877cadb422bd208fb65de3))
* **web:** TV Back climbs a long page to its top, then the tab ([d1cb804](https://github.com/momotusx/momotus/commit/d1cb804699d15822eb59e5bcd68fa2c4deb1130e))
* **web:** TV Down at a column's end stays instead of crossing over ([306100e](https://github.com/momotusx/momotus/commit/306100e28cbdadd3748fe698292f50ce705e76a2))
* **web:** TV draws its keys for Search and links with no system keyboard ([821120d](https://github.com/momotusx/momotus/commit/821120dc103ecf9cf1744b7221cb79b4f399465f))
* **web:** TV fields let Left and Right out at the caret's end ([fa62173](https://github.com/momotusx/momotus/commit/fa62173493fd56308c0c2b7ab345ba3d60ae32e0))
* **web:** TV key rules stay on TV and leave a field's draft alone ([fdc1549](https://github.com/momotusx/momotus/commit/fdc15495f9128630dbe8a64bd219aa127e2a14c1))
* **web:** TV Versions from the player opens over the play, Back resumes ([b313e3b](https://github.com/momotusx/momotus/commit/b313e3b034e5e753deb17b8dc1e58de03f5cb64a))
* **web:** Up and Down on TV keep the column past a tile off screen ([b5173ad](https://github.com/momotusx/momotus/commit/b5173adb75e481df1549a9b99ea85745dc6f90c1))
* **web:** Up from Search's first result reaches the scope pill on TV ([fefab72](https://github.com/momotusx/momotus/commit/fefab7208e659d9a21f9306f5edc1f71209cce37))


### Performance Improvements

* **web:** a D-pad move lays the page out once ([f88d8d7](https://github.com/momotusx/momotus/commit/f88d8d71c9b6c0906d52b3a86b6373b763bcd758))
* **web:** a held arrow drops repeats until its last move drew ([c72139a](https://github.com/momotusx/momotus/commit/c72139a6cfce5e7a8cd03873b0004d876053e939))
* **webos:** focus lands at once on the TV, no eased transitions ([cf77883](https://github.com/momotusx/momotus/commit/cf77883615c25de4fa01aebfdb0e3113ff93d773))
* **webos:** Home rows join and leave the page when the TV is idle ([5df6c99](https://github.com/momotusx/momotus/commit/5df6c9975d5e9f1e28039aaf9b0e5abfbec2b2d6))
* **webos:** Home's rows slide on the compositor ([db74016](https://github.com/momotusx/momotus/commit/db7401664d06ec34fe8293a12153c50021b9f550))
* **webos:** posters show once decoded, without the fade ([bbe1f23](https://github.com/momotusx/momotus/commit/bbe1f23f909d72d7b9f797d52a081d4c8434bc26))

## [0.7.0](https://github.com/momotusx/momotus/compare/v0.6.1...v0.7.0) (2026-11-26)


### Features

* **apple:** the Mac app updates itself with Sparkle ([94ea075](https://github.com/momotusx/momotus/commit/94ea075bdc4d1ddd0c5db53dce2d759d0e8f3142))
* **engine:** Windows network, disk and name support for the torrent core ([ae909e4](https://github.com/momotusx/momotus/commit/ae909e44403cee0e4a13b11209a147307101ab6b))
* **windows:** a Windows app with its installer, built and smoke-tested in CI ([c5073b0](https://github.com/momotusx/momotus/commit/c5073b096f3ab70214eb1b07c183ea383fdcdf3f))
* **windows:** Momotus updates itself on Windows from the signed feed ([6aa6a25](https://github.com/momotusx/momotus/commit/6aa6a25400b70fcdccfc16ab0b6ed1fef09d9594))


### Bug Fixes

* **engine:** NTFS allocation read from its allocated ranges ([cc03ecc](https://github.com/momotusx/momotus/commit/cc03ecc47023786724144236cc4e6af86d9717fa))
* **engine:** Windows dials IPv4-mapped addresses as IPv4 ([c21833b](https://github.com/momotusx/momotus/commit/c21833b992e4d61e7fe4ae683fcc99a29e290ec3))
* **windows:** one launch at a time, a steady port, and the core watched ([21339a5](https://github.com/momotusx/momotus/commit/21339a523aa9a54cba9de870291a957f7eb6b62a))
* **windows:** the launcher's mutex has the Security feature it needs ([0bdd936](https://github.com/momotusx/momotus/commit/0bdd936d55e5bc9b2d1576cf376556e66090b550))

## [0.6.1](https://github.com/momotusx/momotus/compare/v0.6.0...v0.6.1) (2026-11-23)


### Bug Fixes

* **web:** a resting pointer's repeated place keeps the Incognito warning ([7bab550](https://github.com/momotusx/momotus/commit/7bab550e6392a148038d79d272544a45e90b3d34))
* **web:** the app's own focus moves keep the Incognito warning ([1099b17](https://github.com/momotusx/momotus/commit/1099b17b731d3e6fb3552e3e1af7aa8aad1eaac5))


### Performance Improvements

* **plugins:** a provider out of CPU twice stops, and passes yield to the app ([999b428](https://github.com/momotusx/momotus/commit/999b428f696d8a75db28bca06f0d83cf323df7a7))
* **plugins:** a provider's runs out of CPU are kept with its script ([b4a729b](https://github.com/momotusx/momotus/commit/b4a729bae5dfe1560d457b2c67031cb0b9e828bb))
* **plugins:** each provider script is parsed once, kept as bytecode ([bc48798](https://github.com/momotusx/momotus/commit/bc48798cfc2897193e335e06ed12e0b0fe512e62))
* **plugins:** kept bytecode carries the source, one run per call ([d33b0f2](https://github.com/momotusx/momotus/commit/d33b0f2f64e27f33d23dffe3715b63741271a2df))

## [0.6.0](https://github.com/momotusx/momotus/compare/v0.5.0...v0.6.0) (2026-11-23)


### Features

* **android:** the app updates itself from GitHub Releases ([b3a16a4](https://github.com/momotusx/momotus/commit/b3a16a409c22032a2fe326ce35d1075bcb41c88d))
* **android:** verify the update feed and pick this device's APK ([7e2656b](https://github.com/momotusx/momotus/commit/7e2656b38b61b57b9bfff029670fdf4ec9bed0b6))
* **webos:** About shows the app's update and Install, Home a quiet line ([79f8878](https://github.com/momotusx/momotus/commit/79f887848fbaf4a1050073a5cfcd26863347d4eb))
* **webos:** the service checks for updates and installs the new IPK ([62f2503](https://github.com/momotusx/momotus/commit/62f2503924acf2ec54313deb609f2c101f631d2c))


### Bug Fixes

* **android:** a benchmark build is always silent ([c66d033](https://github.com/momotusx/momotus/commit/c66d03379fa4cee8fd9d30400d26efe5fa30cfcd))
* **android:** a benchmark build plays silent when a walk asks ([46f65eb](https://github.com/momotusx/momotus/commit/46f65eb7ad35838a3e6b39bf1baeb28c51a89b8b))
* **android:** a fire-and-forget core request cut short by shutdown is not a failure ([e282a8d](https://github.com/momotusx/momotus/commit/e282a8dbad6ff62c4d56411bc8479c2e8fe47762))
* **android:** state flows never miss a change made while they first read ([2b7a6c3](https://github.com/momotusx/momotus/commit/2b7a6c3eb708c3e6edcf343f79d1dbe35769234a))
* **apple:** a card a scroll brought under the pointer lights on a move ([e3d8209](https://github.com/momotusx/momotus/commit/e3d8209fcaaeed630173a9db3a3df1f9f5a32a88))
* **apple:** a shelf is asked its height at its width alone ([91dbba5](https://github.com/momotusx/momotus/commit/91dbba5fad5f7e69e6527599d453b1eceb8f2baf))
* **apple:** art draws the current url's picture after a change ([a5678b8](https://github.com/momotusx/momotus/commit/a5678b8390c2d0d1fd0eaa08de6f53f2e4128c6f))
* **apple:** the spare trailer web view goes with playback and low memory ([1ff4e96](https://github.com/momotusx/momotus/commit/1ff4e9679cf5e8bd5b53fe25e07ce78ec4208e4c))
* **design:** the brand mark is decoded once per process ([f3adb9d](https://github.com/momotusx/momotus/commit/f3adb9d0d82b3006566c81bad57e9313cfda3276))
* **engine:** a window that holds its budget is never stopped as growing ([b43cf12](https://github.com/momotusx/momotus/commit/b43cf120e558f793574eeed3bbd85b2e60f8c6d9))
* **turkcealtyazi:** a request cut short spaces the next from its end ([ce451fd](https://github.com/momotusx/momotus/commit/ce451fde265f6b6d34f6302e272d7369b566aa0c))
* **web:** About and error reports follow the release version ([30242a3](https://github.com/momotusx/momotus/commit/30242a3bca5abfc1fbafb6c2fd5d7d10f7309489))


### Performance Improvements

* **android:** a drag or fling keeps a preview waiting until it ends ([04bdfed](https://github.com/momotusx/momotus/commit/04bdfed31c493b8fbaa798c97faf99d9a32a7cd0))
* **android:** previews start only once input has rested ([2dd1e67](https://github.com/momotusx/momotus/commit/2dd1e67ac008a88ff832b4fb79ba1ec347538111))
* **apple:** a card a scroll carries under a still pointer stays unlit ([9e839e3](https://github.com/momotusx/momotus/commit/9e839e3db807271b3ff7075ee599b86aaefdf02c))
* **apple:** a let-go trailer web view is the next player's spare ([fb6a5cb](https://github.com/momotusx/momotus/commit/fb6a5cb4e945dee4c4c9348771a04f14a6b0f1d3))
* **apple:** art already in memory draws in its first frame ([24d6029](https://github.com/momotusx/momotus/commit/24d60294f5c00080cd9a17978664ab815b63abd6))
* **apple:** places fill their frame without measuring every page ([b1aa9b3](https://github.com/momotusx/momotus/commit/b1aa9b3a96f6fbcfba40c2cb03da19d39715ad14))
* **apple:** shelves measure their cards once per width ([25eea3b](https://github.com/momotusx/momotus/commit/25eea3bddb7cb3e500bb39c786381a8862704b89))

## [0.5.0](https://github.com/momotusx/momotus/compare/v0.4.0...v0.5.0) (2026-11-20)


### Features

* **deploy:** deploy.sh ships a relay binary built elsewhere ([e6e33cd](https://github.com/momotusx/momotus/commit/e6e33cd8674ba22314ab545fdf4d8d8d5ed708aa))
* **deploy:** relay units, deploy and backups take an instance file ([fc703ff](https://github.com/momotusx/momotus/commit/fc703ffe54da97a74f722aa4198a16e07b581995))
* **relay:** an identity file may list its own brokered sign-in returns ([b56e637](https://github.com/momotusx/momotus/commit/b56e6379c248f303bc9c0e37ded7755522ed082c))
* **sync:** app registers behind traits and an escrow mode for the relay ([c52a4ef](https://github.com/momotusx/momotus/commit/c52a4ef3d444174372e1b84e5d191daf43889dfb))
* **web:** webOS title pages start no trailer by themselves ([06c18d2](https://github.com/momotusx/momotus/commit/06c18d259b3299510b317b93b428f94a89d27516))


### Bug Fixes

* **deploy:** the relay deploy checks the published main, not the old trunk ([e96b2e6](https://github.com/momotusx/momotus/commit/e96b2e69dee71cba7f77579d2021cfc00ba647d2))
* **engine:** a message is answered after the events queued before it ([6091d6a](https://github.com/momotusx/momotus/commit/6091d6ada75b0882016e26cd03ce47588158817b))
* **engine:** the trim keeps what a play resumed there fetches at once ([0f1c2ce](https://github.com/momotusx/momotus/commit/0f1c2ce32286b18794ea48602d151c526496c5a3))
* **runtime:** Home's decode limit comes from mq_rt::parallelism ([15a99b6](https://github.com/momotusx/momotus/commit/15a99b66cca4832a0253dee7fe06d3f7166ebc1b))
* **web:** a kept Home gives up the focus when a title opens ([aec5634](https://github.com/momotusx/momotus/commit/aec563414502f9f0c4ae5ca6ad3313a159b66601))
* **web:** a kept Home shows no Undo of its own under a title ([d469fa6](https://github.com/momotusx/momotus/commit/d469fa64686838e3179e4c28a582c38383941392))
* **web:** a new search query renders with its first screenful only ([cb284e8](https://github.com/momotusx/momotus/commit/cb284e8dc6825ef1f84937a76876659b31988be4))


### Performance Improvements

* **addons:** cache lookups run off the core's workers ([37a6801](https://github.com/momotusx/momotus/commit/37a6801a1178fc66b10c5ea2cc804df338836f55))
* **runtime:** a snapshot equal to the last push is not pushed again ([1774c39](https://github.com/momotusx/momotus/commit/1774c396d681d9a50a1e3fa7a7bdd3cf9e2fc29b))
* **runtime:** Home reads its catalogs off the core's workers ([3099c27](https://github.com/momotusx/momotus/commit/3099c278dac88c615f1b648ad15b903cfbf9bc90))
* **runtime:** Home reads only the titles a row shows, on every worker ([498efea](https://github.com/momotusx/momotus/commit/498efeab28eacd14af67e51493280851f2e6a05d))
* **runtime:** Home's row answers never come back as a reset ([89e30c0](https://github.com/momotusx/momotus/commit/89e30c089ce9d4b9c0a98e94e9bc998348d853cd))
* **runtime:** tile images at the size they are drawn, not the largest ([e49657f](https://github.com/momotusx/momotus/commit/e49657f6cab0cbf4027607f700a218ebd10b3968))
* **web:** Home waits under a title instead of being rebuilt on Back ([16b69e4](https://github.com/momotusx/momotus/commit/16b69e4e8013c512a724b595c975a294559f1722))
* **web:** row scrollers stack their own tiles ([3c6c722](https://github.com/momotusx/momotus/commit/3c6c7220ca6067afab9b87af155f03df428acb63))
* **web:** search builds its hits as the list nears them ([2a21651](https://github.com/momotusx/momotus/commit/2a21651fbe2e76df419fe087d605f6bfc8e523e6))
* **web:** title links render a plain anchor ([345034d](https://github.com/momotusx/momotus/commit/345034d405779e8f7a264cf13dddcf9dac661257))

## [0.4.0](https://github.com/momotusx/momotus/compare/v0.3.0...v0.4.0) (2026-11-18)


### Features

* **bridge:** a free port, a start heartbeat and a set device id ([88eef50](https://github.com/momotusx/momotus/commit/88eef503bc175a4e03ff12f45a12dbc962f7014e))
* **bridge:** a token, parent exit and an armv7 build for the TV ([338521d](https://github.com/momotusx/momotus/commit/338521deae3b4e65c63d17499d7a99464d5c0637))
* **engine:** bound peer dials in flight and per minute ([0368a62](https://github.com/momotusx/momotus/commit/0368a62d610a001e850f285a1610b9e5e54d306e))
* **web:** downloads on webOS with the native core ([fcb9dc9](https://github.com/momotusx/momotus/commit/fcb9dc9ac80f6b760f5560ec38298464613c6c51))
* **web:** error reports on webOS with the native core ([bd52287](https://github.com/momotusx/momotus/commit/bd522878011ee604592f14005d7137b9ca8b91dc))
* **webos:** keep the wasm library on update, start on a free port ([af3357b](https://github.com/momotusx/momotus/commit/af3357b8e8024cb1f44b3673011cce2eac16bf1a))
* **webos:** the service runs the native core, the wasm one as fallback ([b7731af](https://github.com/momotusx/momotus/commit/b7731af7d70291b2e7be6599964c852789d24b08))
* **web:** webOS lists torrents and header streams with the native core ([9267db7](https://github.com/momotusx/momotus/commit/9267db760139cd28270b37e65363592aef602f84))


### Bug Fixes

* **engine:** 32-bit Linux writes and punches past 2 GiB ([4055884](https://github.com/momotusx/momotus/commit/40558842354740ee935c3ebb2bc32452ef1a2a99))
* **webos:** bindgen gets zig's C headers as absolute paths ([53f8be9](https://github.com/momotusx/momotus/commit/53f8be942335b36d9d7ced42e0bd4b4d32a881e2))

## [0.3.0](https://github.com/momotusx/momotus/compare/v0.2.0...v0.3.0) (2026-11-18)


### Features

* **streams:** a direct-only player hides streams that need headers ([3c2ae2e](https://github.com/momotusx/momotus/commit/3c2ae2e04e0370111648d90da0b2c55f9acb2bff))
* **webos:** mq-rt runtime shim for the wasm core ([07a5fd7](https://github.com/momotusx/momotus/commit/07a5fd7f9a981cbe8d8ba371a9eea187a7013569))
* **webos:** run the core's HTTP through the webOS host ([ac4cd42](https://github.com/momotusx/momotus/commit/ac4cd424bf7630d190722437f376b47486734db5))
* **webos:** splash, icons, Try again on the stub, package.sh end to end ([924eea2](https://github.com/momotusx/momotus/commit/924eea2d31b0fed869a9a582cdcc795948c77a5a))
* **webos:** SQLite over the webOS host's files ([96597a0](https://github.com/momotusx/momotus/commit/96597a02b0b2b578db8879ec770f1b72bc732a5e))
* **webos:** the wasm core, its binding and its build ([2b61ce5](https://github.com/momotusx/momotus/commit/2b61ce5be62f9f672456d2945447cf418053120b))
* **web:** webOS asks the core for direct-only streams and its probe ([6fb05a6](https://github.com/momotusx/momotus/commit/6fb05a6c79310044c026fd82e7ef733548c61851))
* **web:** webOS player, Settings and modal fallbacks for Chromium 79 ([4a53bf4](https://github.com/momotusx/momotus/commit/4a53bf4e47a38fc01402f69cfd3d6a6d0710cbff))


### Bug Fixes

* **core:** Versions says why nothing plays without waiting on the Archive ([04a3ecb](https://github.com/momotusx/momotus/commit/04a3ecb398c127073124f3a0c410e990a635657b))
* **streams:** a direct-only player hides a stream whose URL carries a login ([13eceaa](https://github.com/momotusx/momotus/commit/13eceaa9fbc520dd5c6e2ad596a99ef1c2199001))
* **web:** a hand-picked version waits for the Archive and plugin passes ([c189a9c](https://github.com/momotusx/momotus/commit/c189a9c5d2db9445ea1621feee9d8905542d97ae))
* **web:** inert fallback never leaves focus inside an inert region ([4c7b0be](https://github.com/momotusx/momotus/commit/4c7b0be760a560b60b84acc95f7ccef2d499522f))
* **web:** inert works below Chrome 102 for every caller ([64f5791](https://github.com/momotusx/momotus/commit/64f579139f7364ce11110a3f2d166d4b36293e05))
* **webos:** a capped response no longer resets the next request ([8695342](https://github.com/momotusx/momotus/commit/8695342f03df941f2c23c09c7e60283c5978c9d5))
* **webos:** a request waiting for its host's slot ends at its deadline ([ae1ce2a](https://github.com/momotusx/momotus/commit/ae1ce2a505490e7a670e861d02f6aab421d5b54f))
* **webos:** each page socket gets its own Session in the core ([50dea55](https://github.com/momotusx/momotus/commit/50dea558ce5980f4f3600a61d628d80795a91e5b))
* **webos:** no new core starts beside a stale one that is still alive ([2f96889](https://github.com/momotusx/momotus/commit/2f9688927843b3a4bba24429464bbde592dbaa97))
* **webos:** package.sh reads the archive listing before checking it ([5327d25](https://github.com/momotusx/momotus/commit/5327d25530b513dad554d7ac10da9ded2a42360e))
* **web:** script selectors the TV can parse, checked from the AST ([01cb28c](https://github.com/momotusx/momotus/commit/01cb28c3b4abecb92b288f31c5b15bc7dbcd80b0))
* **web:** the Settings list keeps its icon gap on Chromium 79 ([c4e2318](https://github.com/momotusx/momotus/commit/c4e23189967730284a932d1b4d28a846449e6812))
* **web:** the sign-in autofocus selector runs on Chromium 79 ([6bb819d](https://github.com/momotusx/momotus/commit/6bb819dd921c15fa158c73d394eaf708c35ff2e0))
* **web:** the TV's poster wall and trailer frame keep their shape ([078551b](https://github.com/momotusx/momotus/commit/078551b77c821bbf0250d82382c3744dfacc1bec))
* **web:** Up and Down leave a text field on webOS ([2e6acd7](https://github.com/momotusx/momotus/commit/2e6acd79ce43601fdc24df7832874029f351b9a0))
* **web:** webOS build fails on an :is() it cannot pad to its weight ([17cf712](https://github.com/momotusx/momotus/commit/17cf712ecca4fbc277ec0feef804eea333d0ef38))
* **web:** webOS player focus ring follows a pill's radius ([5c352fb](https://github.com/momotusx/momotus/commit/5c352fb4461b2101f5f7405cdce41b1e0344d502))
* **web:** webOS speed pill follows the core's word on the lease ([161d98c](https://github.com/momotusx/momotus/commit/161d98c1d4b55a60e1048b45c64c40e35f0c2f6b))

## [0.2.0](https://github.com/momotusx/momotus/compare/v0.1.0...v0.2.0) (2026-11-18)


### Features

* **android:** Zap on phone and TV with the player's zap mode ([6db340b](https://github.com/momotusx/momotus/commit/6db340b21fce4756a841f1f3e30842c5c5eb489d))
* **apple:** Zap on iPhone and Mac with the player's zap mode ([b5af86d](https://github.com/momotusx/momotus/commit/b5af86d74e5a8cd3e93a37e13cc3c67e1f087e35))
* **runtime:** zap deals a random title from its middle ([06da07b](https://github.com/momotusx/momotus/commit/06da07ba5dc758fbd894b28fa482edaa1d8ddf30))
* **web:** Zap button, zap page and the player's zap mode ([47e23b3](https://github.com/momotusx/momotus/commit/47e23b35b02233263e80b4c6301d1be71e74f2c5))


### Bug Fixes

* a zap waits for its start instead of zapping on at the 20 s offer ([4ce0441](https://github.com/momotusx/momotus/commit/4ce04418eff2709eca35550be9b295b5d6c16811))
* **apple:** What is this? panel never sits under the phone's transport ([69e8e58](https://github.com/momotusx/momotus/commit/69e8e58c8a4f16db1eafc1ea2471da56c54da321))
* **runtime:** a Resume does not keep a release that did not start here ([bac8166](https://github.com/momotusx/momotus/commit/bac81664ab82d33166bd1a1f03b3c016ce86d5a7))
* **runtime:** a swarm sending too slowly to start moves on at 30 s ([476a8fe](https://github.com/momotusx/momotus/commit/476a8fe670f55bf6468d322cb609d1b23b302e56))
* **runtime:** a zap's start holds in a file shorter than its runtime ([26f8621](https://github.com/momotusx/momotus/commit/26f8621d6b5bf749012e2b575cb820ac9a889aa7))
