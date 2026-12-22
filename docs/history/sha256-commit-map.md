# Commit map from the SHA-256 repository

On 2026-12-22 this repository moved from Git's SHA-256 object format to SHA-1, because Swift Package Manager cannot load a SHA-256 repository by URL. Files, authors, dates and messages are unchanged; commit IDs are new, and commit signatures were dropped. Records written before the move cite old IDs. The old repository, with its pull requests, is CirclePost-SDK-Archive.

| Date | Old (SHA-256) | New (SHA-1) | Subject |
| --- | --- | --- | --- |
| 2026-12-22 | `10026c60e2280218f7d3ee9aab708c18438183ad0f68f6cc386c7dbb4aa38618` | `d4228f6c404a008eef157fcb645358718627ec7e` | Merge pull request #10 from ThorFuchs/claude/project-thread-epyc6m |
| 2026-12-22 | `a58f2a00dc8cf9881d6c8012fe4c4a29635254a25380ca9e900c8e2f9d6c8887` | `13e20f380b511b799d7828c7cc4bf3fa75d066ee` | SDK-D22 accepted by the owner |
| 2026-12-22 | `17e2692732e31067a5e0d062edd3b8dab0b9435e3bd77dc8ac4d0b7ba0c77c00` | `bf23824236c9fa4539033a999a259c7fbfb26022` | Swift-SQLite 1.7.0, iOS interop variable names, SDK-D22 proposal for S17 |
| 2026-12-14 | `e293d06dfed92edc4334349470e08355079cda8ca51bff111a4bda54144c0ee0` | `4d0a422b7a66377393db663c1383f0a5cad44446` | Merge pull request #9 from ThorFuchs/claude/project-thread-9ul7hu |
| 2026-12-14 | `b6de5107f4d913782dca4950f6896c18abf4ec08b5f1622024f9a33bc5ea2fd6` | `586a33086fefeea91467aad5c678c9bf5cf99a50` | S16b-2c: Swift CirclePost client over the core, one module CirclePost (SDK-D21 §3.7) |
| 2026-12-14 | `3795ad1464d5601460c5749c14fe1c84a640abb571a5bb245c0ed73a7099f93c` | `df3a9ee14bfcfbea71075bd5952aff3a304fda40` | Merge pull request #8 from ThorFuchs/claude/project-thread-9ul7hu |
| 2026-12-14 | `9daf60d234fe388c2a00848adcb271e7af13ba8c86ca6c77412de4e5fef05742` | `9bed4418b5de97c59b32ccc28e8a8d7c41d5f54d` | S16b-2b: CircleSession in the Rust core, one CirclePost product |
| 2026-12-14 | `81deb3f43023b0617f636f02ef6174c59dcd1773f611e85fd48f6047bee9091b` | `008750b96c1f72e2b4971b8bc40101456c85e096` | Merge pull request #7 from ThorFuchs/claude/project-thread-9ul7hu |
| 2026-12-14 | `6a4312a0ff57e6c8ccf2c4c901fc827694da7e04ccc50a5f3e11ab5dae990688` | `c1bd2b1747961383decbc24e3eae31ce7bd5bc35` | S16b-2a: name error details 'detail', not 'message' |
| 2026-12-14 | `fe2c26499effcdd19d048cc15fa8f394549f4c451d7f9d942e57bc1c6f942fe9` | `aa9608f2cb21a9f0ff7032c9ca8954e3293e578c` | S16b-2a: core session over the FFI with a platform signer callback |
| 2026-12-14 | `a273a4d030b94fdf22c11ed5e64d25da0eb4c38a9bc239c86e8f904b3271ae04` | `276470213984db2a0fe0e72dc51ea869db99c75a` | Merge pull request #6 from ThorFuchs/claude/project-thread-9ul7hu |
| 2026-12-14 | `19ce2a3a1f2a138acfa66b05d4d13790a52d78bdb7a7f08d05e3373a518b7b81` | `9a6c6ccf6650d72eb5216cba587b073b0f9c0773` | SDK-D21: three-step cut accepted by the owner |
| 2026-12-14 | `356e0677f9478286596f45f0abad92f3c7df07bffc2b49ec4eb0120c56ef127c` | `e03657e674c57eea05bf69a6c6fef9c7bbf6539f` | SDK-D21: S16b in three steps; S16b-1 record; READMEs |
| 2026-12-14 | `085799557727a989cad3796df82acfebea6cb260c65eb7943187965a819ac63b` | `973782d0c16c73caa9d07fdc92ffe2b5014f045c` | S16b-1: Delivery names (SDK-D16 item 9); scripts, package and Kotlin onto circlepost-ffi |
| 2026-12-14 | `382728b4e488c933baf8d63b1ca310e00620712572fdf99b73d397a604237524` | `c3e88bd7089fde55e712d1aa42bdd7c5ea2e0d62` | S16b-1: circlepost-ffi is the one UniFFI library (SDK-D21) |
| 2026-12-14 | `96adb1c4ad635702ba523e0446f63b9c40fa5c167dcaf6734899ecd47d386dc1` | `f2d28a80fdb9531f050ece36da0e82ee0b364ea6` | Merge pull request #5 from ThorFuchs/claude/project-thread-9ul7hu |
| 2026-12-14 | `8182d776716006286288aa06845ed97f1108649992d51630835b272aea01ed16` | `aa6087f3894d91acb5d8e3f5bfd43c6191a63685` | S16a: code pairing over the carrier in FormationHub; SDK-D20 |
| 2026-12-14 | `a145b6098116b8d5534b51e151dafd09f08815924168a80e9d7ef5da5a5a2c8b` | `d1a0a0dbaa55859339ac49c997b136f8f07434f5` | S16a: CP-PC-001 code pairing in the circlepost-mls UniFFI surface (SDK-D20) |
| 2026-12-14 | `59e26baba50e0543e364e9df9837f2126eb6b2b9685c43ae5e9444a432ce0382` | `b9a526bd7a1c80f5353797fa61057900ca6bc249` | S16a: formation randomness through the core's Rng (SDK-D20) |
| 2026-12-14 | `049c313d38b3097123433a4c89d72f012e83d5b4104adb9191fb43c4a51f77cd` | `4eb183e29cab5cadc453837508c395d37c28d461` | Merge pull request #4 from ThorFuchs/claude/project-thread-9rp0zb |
| 2026-12-14 | `dce0462f9a5aeefe63056ff46b9fc249781a9a6b4efd4f22fac968d4dfb4c13c` | `494749fc24112cd3fd9d02eff0345391417cc3a3` | Merge pull request #2 from ThorFuchs/claude/project-thread-jh3ene |
| 2026-12-14 | `0082a1600bff4e0c40f1adb9f7a07035630175a321b503500d77a0a86c5a6e08` | `2549622a2f01f8806e225509a0678e2d2781553d` | SDK-D19: CP-E04 in force |
| 2026-12-14 | `efe14ad8621cdcd00a198bc06aedaf6967d27a61a40eceaa28c8040b74dfe95e` | `d3dd5a79fc68c824aa1062fc4bc36958f9f01f65` | S15b-2: admit pakery-cpace 0.6.2, CP-PC-001 code pairing in the formation machine (SDK-D19) |
| 2026-12-14 | `5fcf00f7ae69a42be575d6b61fdb96489e6c13c1a36b5cd59b1e9eac15649485` | `2184d9a422f1439352cd2eadb4b391262f04fade` | S15b-2 (part): CP-PC-001 code, derivations, carrier messages and Pake trait in circlepost-core |
| 2026-12-14 | `eb37e3c6bff09a9c1fe562211aa4b1864c82f15647f693c352a22546a5a1a1d2` | `01de82915df319495c03122c09522e55926d45ca` | S15b-1: session machine in circlepost-core, SessionEngine over circlepost-mls; SDK-D18 accepted |
| 2026-12-14 | `4657f8cff400af16b115b716fd7f844937481dad4dddae2747dc8a60abcbf5c1` | `243c3d1d152da6f00a174392b7a6ebb2840bfe3f` | S15b-1: formation delivery exchange in circlepost-core (signed requests, outcome mapping) |
| 2026-12-14 | `5ca8422d3436a01dbed33333618ae601e49cacc89cf4597250170259b5d9dc44` | `35e74be5f188e1b003e158d1868dccbb4d010b53` | S15b-1: move CP-FP-001 formation into circlepost-core behind MlsEngine (SDK-D18) |
| 2026-12-14 | `2acedfb833467fc1514adb96e16d358f032ec0ff87ab29bcbe63daa409cbcd2d` | `80aa2ba2c3f3771e096959873810ac9584190820` | SDK-D18: S15b plan for session, formation and code pairing in circlepost-core (proposed) |
| 2026-12-12 | `8140e4f19d82f03c73d270f9836a33fbb21aabf68670bb8cb976cc4deefee12b` | `f896f9a56e24f8fe116925c8c137780103769ec5` | S15a: Rust workspace, circle-mls -> circlepost-mls, circlepost-core (SDK-D17) |
| 2026-12-12 | `895808fc0d7f4f5ff946311b7c4e9fcccaca3068f9defdc2908b0aa0f86a6bca` | `49da2863b824a823e3cbe8c7eb739f5b5bd13f0a` | SDK-D16 accepted; SDK-D12 superseded for the terminal client; S15-S20 re-planned |
| 2026-12-12 | `531b8b277e16ee078686791ca17d6884824970f41e99c2a78ff421c04bc189f7` | `3b359287cbe2b9bf04880055892b720eb7844ac4` | SDK-D16: Rust SDK architecture and circlepost-* names (proposed) |
| 2026-12-12 | `4bfa7c34c396af7721dac8c7d394a368a83c0f6e2cc07d8871664408480013a2` | `04561e4d356c08cf1b6e9f3ddb8283def505731c` | Client admission in the Swift and Kotlin SDK (CSDK-CA-001, SDK-D15) |
| 2026-12-12 | `e01556cfe084e48928fd2b3ed0b3c93e6abdb20d3683f58f0f244ae19a2c6801` | `7610316300cb58420a1e8e859a4c32dd86c60148` | circle-mls: CP-CA-001 admission token core (CSDK-CA-001 CA-4) |
| 2026-12-12 | `b112c7061c800fddc9883a9917eb0d356ca475ae5507520b8a72b194f4830964` | `d82c0989e1d7b875933178384b81d1e3e7fa2478` | Edition 0.1.0-draft.23: CirclePost rename (CP-E01) |
| 2026-12-12 | `c0b979450c2cd198e33eed7c84f8b6487058c73cc390d160ca2143c65e64242c` | `51dca3b8cb2ab620c6f11f4476b8d2d224a5dade` | Move provider/ and monitor/ to CirclePost-Server (CP-E01 §6) |
| 2026-12-11 | `ae342fea1a0fe6e2e3b009994f3c2ba50c5fe2e5ffd11c3152e386839e3ddb6a` | `be459bddd7092f4f5756d5b92c61e1797a892e96` | S14b step 3: Circle-SDK on CDA 0.1.0-draft.22 (E04) |
| 2026-12-11 | `1114da5f3c37b364d69d05172d93fa543bdccd632e2ebfeef7c2b4e5165d3545` | `58d7007247013cabae7aaa5aeb53f4cfbec642e3` | S14b step 3 (WIP): Swift SDK layers on CDA draft.22, in progress |
| 2026-12-11 | `3421b65aaef576e82e826db9b0a60e7e76b8699c46aab1ac768402da8cefbdca` | `10271b1e2e6d84d8d87f2de001db6e2d914cd357` | S14b step 3 (WIP): Kotlin SDK and session layer on CDA draft.22 (E04) |
| 2026-12-11 | `ffff54ab7c4a54b798812b4dadb5434a4582f4af5a1bccbdad8835b6070afa49` | `6854452c008e06b875e7e650c55a6d612b8b93e8` | S14b step 3 (WIP): circle-mls on CDA draft.22 (E04): FormationID-keyed formation, group_id = FormationID, pinned provider CircleID in AAD |
| 2026-12-11 | `d4d08896b8b8ecfda334fe1d18da8b6e699c712b5049802648ecd8425709c5b5` | `2985b1566726b08e48226b491057c0371246b007` | S14b step 3 (WIP): Swift local provider on CDA draft.22 (E04 provider-assigned CircleIDs, /v1/formations routes) |
| 2026-12-11 | `e9c8d100cbf03b9e255ebd7b593d5e4e25d79a612f98ba358f2548b69acbdda4` | `669bc8c3486c4f64730f2cd1d01aa8b6744dc5e9` | S14b: track CDA E04 (provider-assigned CircleIDs, draft.21) in README and CSDK-CA-001 |
| 2026-12-11 | `f161f5366de8982ae29989812843fc9dbddfb6916041d7ca278e7f25d3a27a07` | `c9cba0d036007f527255a690ae9087e11f06c12e` | S14b proposal: CSDK-CA-001 client admission and envelope credentials |
| 2026-12-11 | `831d537da644585bcb05d07c1664f51ac47ce5895fb7e8f791052d77d4ca32c6` | `56cb6399f500ff1a49811fc3d4cde1fe4cbef3ed` | S14: CI swift-linux on Swift 6.4; macOS/iOS evidence in SDK-D13 |
| 2026-12-11 | `52aa68d794f6dba34690a35660f7586db66fbba8a2463a3e49964389a4208072` | `ac7b1b2d567c41f3dac00ac86e91babd91ab0a02` | S14: local profiles (CSDK-LP-001), async ChatStore, CircleChatSQLite, file key store |
| 2026-12-11 | `1865769922437ead48f29494cd058b0c2ba8aceb6a8b9b760fe92d19eb253c45` | `a70fd07eaf982f5b2d9e6ce419d147fdc0871b6a` | SDK-D12 accepted (swift-tui); CSDK-LP-001 references erratum E01 in force |
| 2026-12-11 | `aecfe85cbf25442a5b08b003822b46ab9b93b780197da8fac293e786bda1c097` | `be01b551c287d25c52ada33a5d9e32c4d371da20` | CSDK-LP-001 local profiles; SDK-D12 TUI library spike |
| 2026-12-11 | `93e1d6e34a5ace6f194ea3a424c71d41d27b400a7b69977bd624f12241aa105c` | `acdc3feb41a8d210fd0e7608cf7bd02fa5aa6ad2` | S13: iOS demo chat (CircleChatKit, demo/ios), SDK-D11 |
| 2026-12-11 | `dfc07f3d046c90aa5d502a80a2cdcb891e493e33cacd03f45e5793e0e604768f` | `3934b14f449b0d5e4a53c8de1ba76b41ba054ffb` | S13: the UI test starts its own local provider and reports its requests |
| 2026-12-11 | `f458310c247af0e339b024f0f876d3b1894605a6c7187da5c3bba00028e6b4f3` | `00e0801c4eddce99a8b3773742a33f6fd08a777a` | S13: two-device UI test for the iOS demo chat |
| 2026-12-11 | `7ab14ebba4415867fecbbf7557ef70eb70af738214cdef78b4099b451005e02e` | `5965053a5f71a522787e93643c3cd3af5d56d97f` | S13: slot state unknown |
| 2026-12-11 | `6d2ad59b59ac8d7cb272c13ced89d130878f41932ad77d4456bf33f2faf9a618` | `04e596b3cd74d86957a3031f3d157b6acf6fec5c` | S13 (in progress): CircleChatKit and the iOS demo chat app |
| 2026-12-11 | `d99bdf89b58f58ef9cb1ab8dd45630c8ee9218e3b6223adbacdfbf1763b3380b` | `d8f1882eedcfb989e7fbe3353eae51008ec23c35` | S12: Kotlin SDK for the JVM (circle-sdk, circle-mls, circle-core) |
| 2026-12-11 | `9e554f6c3a222ce85e221e024905a9d2b03482a31c2cf68d788a17d2ce1dae21` | `3aff3ca03aa052977e930e8e27a28d3d6b4c7414` | provider: overview test tolerates a second boundary |
| 2026-12-11 | `fc874da63cba7153693dc241e24d43aa94805133268e4248585e812360fd9fe9` | `39944590ec503d4f7127e53c598459d6646d0d93` | S11: Circle Monitor screenshots |
| 2026-12-11 | `07421008354318785a8ddb2b0f9e991ffbd36480db8b98f3c524227e0f5cbe50` | `4d9d6f9eb772a9ce8950df7d505ed9d34f385198` | SDK-D09: name the build of the interface screenshots |
| 2026-12-11 | `46761ea35ad8278f82dff8454b042ea8357d9fd71ba7acb903a258dbff46caaa` | `f0df97e4199a3f97cb6b51a85c9e3db887a77fcd` | S11: Circle Monitor, a macOS app for the local provider (SDK-D09) |
| 2026-12-10 | `eb4eeea0497742ae917d8c7891b51f4141feecb5b2f3762923c77b2cbf23aadb` | `6775cd13a1a3029bb13cfda3cc360cfb03d2da49` | S11 (wip): interop mode monitor, request log lines, app bundle script |
| 2026-12-10 | `6ef6c1ed2d202c1e6667d555e44dfdc37ebbb23ff1affd8a9a00df9612d974b4` | `1a5cb42bec905cc9cdae305a6b249cfff9074689` | S11 (wip): start the provider at launch, embedded fixture |
| 2026-12-10 | `32c3314e3c2d6e203c29faaae5b74fc31ccc8c99e1bf91289ba0cba4927098e5` | `102097c85b8d213b9e09e0cad9300c49d1de0d42` | S11 (wip): external interop mode, snapshot of both views |
| 2026-12-10 | `9bdf19c1b41a90e49ffb4edc4d5736898e5c4eec9de89607a12eeb7018a36709` | `687e4dd7ce447ee5ee332221b0b31341b418ac08` | S11 (wip): provider overview, monitor kit and SwiftUI app |
| 2026-12-10 | `4600d597582494fdb0673f64313314379055d573e0f7e0881c7c25d0c9a0271f` | `8d79b02d31309a659121d41f91be655853fe6800` | S10: record the Swift provider decision and evidence (SDK-D08) |
| 2026-12-10 | `688549a6016bac17a32e30881732b821cede821626a62c378ba2b8436a85531a` | `4cb739ec66747ab64c7b078e776d7a7e9fdd0906` | S10: Swift local development provider (Hummingbird, Swift-SQLite) |
| 2026-12-10 | `12f45b817fa4df4274e21532aeca36dcde2324eb7a3294c7fb04db221a74d78d` | `126ed0eab70abdd2eac9ba8f7220e6ead0273e8f` | S08: record the app integration runs (SDK-D07, README) |
| 2026-12-10 | `c09b99a18d2d5720ff919f46046a47a5f84ec736b685eb14cbc0a2a3f047ef0f` | `04e37f808e9af68c547b603355a83a51c4491bf8` | S08: check the file protection class on devices only |
| 2026-12-10 | `d6af01abd9019c2286fe9cb2180d31603ec645f6dce59deaff5aec8e55998f26` | `54eaec9499af52ffbd31afafa5051e3f760f9f8a` | S08: CircleMember, authorization key store and engine storage for apps |
| 2026-12-10 | `27cee3fef27efe764c2eca5a5e973a2fd0993adda87cbc653012a99f44e9f3ba` | `ffa491826b1a2ff353caba1b667aba81d34e0bdf` | S07: CircleCore on the iOS simulator (package tests and 8/8 interop) |
| 2026-12-10 | `466ca4a3872dd2fc20c20f55affa5c9f9a2bfa2073f2b249c761076ec59b1fc0` | `b4366033ec6003dd4dc979703bee7da02f32d822` | Interop script: pass TEST_RUNNER_ values as environment, not build settings |
| 2026-12-10 | `1ebdec45e694ef52e886def5e164d54c1ac999f8bf6a95e233cb4b738339f02a` | `2442e1030cb034b400ddf6457865b5ff1fba484b` | Interop script: run the tests on an xcodebuild destination (iOS simulator) |
| 2026-12-10 | `15bad1b9de8155fe3f46a5758437d151f5ee6ae651d0ea82ea76dfab4febe23e` | `007385da0959f0b9bfbd756145701ab93252efaf` | S06: close the NOT_RUN gaps over HTTP (abort, rotation expiry, rate limits, 8 members) |
| 2026-12-10 | `9f5ed510e16a7f4dd9027c56eca0a4b8eb7a9ecc4e6f6e59aaafcd0c4c756faf` | `d0cbd4270afb37ccaa8982e1ed7ad91b8eb35b5f` | SDK-D04: record the macOS run (root package and S05 interop, 4/4) |
| 2026-12-10 | `c5143f407518a0bcc4f7959fbfcff92a7f71511956f0d4761f247debbad27c82` | `73bf4fe907f7789ff484f71db9e5c60c158af50d` | Interop script: say so when the harness does not start |
| 2026-12-10 | `2f8092b5f829873c81885492498ad9ec4f9d3561359ba0db6a1521d65f2cec8b` | `7e76fd7378f8f7c04b406c43709fc39a7513cece` | Swift smoke package: declare the root package's platform minimums |
| 2026-12-10 | `2c9d72a070935aa6cef17859a6fdc34d79d921da9bc9b10e16e51cd8abd954a7` | `d194df160837bd25bfbc5bd20cef2297fda7bf74` | Build XCFramework with rustup's toolchain even if another cargo is first in PATH |
| 2026-12-10 | `956f6e45100e9d29c088017f553ce8e064f2635b3884402850f7a28e7450ad33` | `53268f4c0867f0b9838f5e79987fae439df8953e` | S05: Circle lifecycle over HTTP (leave/closure, rotation, retention gaps) |
| 2026-12-10 | `800d7e57e347d4287eda84aeb4a47cd153499a69a05e45870d1a5129010fc4e3` | `326316fdc37e8b6fe183de8ddce845a58e41e462` | S04: Core/Pull session and two-endpoint interop against the CDA harness |
| 2026-12-10 | `cf06520c15574975b20220bb84109a8ceb7443973ac41a3f091fa89fad1a852e` | `9045683f88533d6640a7d8526b2d93998b10b38a` | S03d: CDA activation, advisory abort and key erasure |
| 2026-12-09 | `4ff9da3670c3e101b1b1c7419595364a0d7de3091032c0a381c5dbcf118736aa` | `323aaea75fe43e46ceeeea6b6de557f509eac17d` | S03c: CDA-FP-001 finalization to the complete readiness set (G03) |
| 2026-12-09 | `e46357cbc19bb4306107a63ba8a611a152c5993b97291ca6b9f35b308bf30a5e` | `1b3d826f1c86942aa3100c1d6ad036b3c0348617` | S03b: CDA-FP-001 pairing and binding state machine |
| 2026-12-09 | `8289567b3dadc3f1982ebe3d54c8bd3654969bcc8b1f164d1a0d9df0580c938b` | `8e8191f3b74077e7673980c0792f9e9caf0d804f` | S03a: CDA-FP-001 formation primitives in the Rust core |
| 2026-12-09 | `12df95000df5ea79e559228ede50d075b51891a8f7ace74b879bde0ebb17ed46` | `4b6c1dd5a86b51d4390199fab41471628a1fc8d6` | CircleMLS product from the XCFramework; fixes found on Apple platforms |
| 2026-12-09 | `f9ede6e77f5984c583c663750bda162d141beef8d6e9ece3073ddc4172bddca0` | `2e6559a4ccf081d74b222fd4b7befef38bd3347f` | Ignore AppleDouble ._ files from exFAT volumes |
| 2026-12-09 | `98b6228259b8f5998274dc97b5b926a8cf0acb7433ac66e2e27ebe2a35da8b80` | `c94dbba92396c137902493cc0b9676737322e52d` | Record first macOS XCFramework build; smoke test scratch path on macOS |
| 2026-12-09 | `8a00118897b2434f7847575c886386efb60269854b2558e714201b7ea7a3d602` | `588709da9d4435fcd2121470953e2557d72b9ad2` | Fix macOS release build: do not strip host proc-macro dylibs |
| 2026-12-09 | `0492c5ff0b135dd6b6c86a081d5a312d0e2498d5bf588d26fa2e04176da36331` | `e2bf13d0bd73719cad3a6063bdfaac9c6e784917` | Build XCFramework outside external volumes; honor CARGO_TARGET_DIR |
| 2026-12-09 | `632fb66ba8f3492ac4bb9716378ae28d369542b5f3a63804a36fafe864d09798` | `7171d38dfe643b2c163798d805cccc1e1e1fa393` | S02b: UniFFI Swift bindings, Linux smoke test, XCFramework script |
| 2026-12-09 | `158a1ea19d7bbfaea09221a1850949fbee9112c9f8da9a6076259bc030872eff` | `f43938018c1f3927cf2a305d213247487d451c26` | CIR-S02a: circle-mls facade with transactional SQLite state |
| 2026-12-09 | `cde98e2a3ce4198449e96214042b3fbcfc9930c257a30287ceb0983d4ccd538b` | `8ac22fc7f89c135ec32d09a25b9a9a7936f20473` | CIR-S01: URLSession transport, response contract and typed CDA client |
| 2026-12-09 | `99afc79a8d50c182e85e7c3631344c3d7c7013c0cd0b5e22037273ec9af56478` | `90a0ed5d33ee49ccbfe9c3bf56891bd53fab32f4` | SDK-D01 accepted: OpenMLS behind the circle-mls facade |
| 2026-12-09 | `8910d1ab157883b6a59ec2b938981d1fb65e25fa7cef84ebf05b752f23468398` | `f7f2f9f37bd2713f2f2b6e1928b821e0d9bf376e` | CI: check out the SHA-256 repository with plain git; rebind fixture provenance |
| 2026-12-09 | `7b84948a0dc9f2aaa6c785ea1d21b8b393a96dd6b172f6c27fc406e404534a16` | `3bc86c8bf4151d5480b19421e6c55f4923205830` | Target CDA Frozen Baseline F1; rebind fixture provenance to the F1 commit |
| 2026-12-09 | `8b312a17efbf7db5b485ec8ac2266fd725ec9e6f965c9b0998e6377ad3023315` | `492095a8cdd4a1fde251280ca4273f973932c79d` | CIR-S00: Swift CircleSDK signing/encoding core and OpenMLS engine decision |
| 2026-12-02 | `9ef0ed9c8a039a701b25dae9a2de557f72644538d98a7f95f94ee924880efd7e` | `f376bbd73890de862b9fe881fa1727312c3ba0cb` | Document SDK purpose and specification-first admission boundary |
| 2026-12-02 | `70cd18ddcc9e598c757b4130e38308876c5691c2eb29869feca81bcbb22cbf0b` | `5d365b452e3e2f2d82c49e2c01f667e7e65f21c8` | Initial commit |
