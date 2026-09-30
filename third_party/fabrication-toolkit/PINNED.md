# Fabrication Toolkit (vendored, unmodified)

- Upstream: https://github.com/bennymeg/Fabrication-Toolkit
- Pinned commit: `7f627b6be76081b962161b9eb9fe3a326a18c915`
- License: Apache-2.0 (`LICENSE`, copied verbatim)
- Contents: `plugins/` (the Python package), `resources/`, `LICENSE`, `README.md`, `metadata.json`, `CONTRIBUTERS.md` copied byte-for-byte from that commit. The upstream `assets/` README images are omitted.

These files are **not** modified for kicad-rs. `crates/kicad-python/tests/test_vendored_plugin.py` checks every hash below; refresh them only by re-copying a new pinned upstream commit and updating this file.

```
539f6587611ae4dba03d1f36bb0d4b99472f26abb87622b95516c9026b83a9b0  ./CONTRIBUTERS.md
f1e35329cecb90444923037b38b9d0b9927d70ef33e820a2195837ab6eb9cfc2  ./LICENSE
3758e67412ca12bf1b9432273f61f5e4ca7b8f15fc13b0a56ebd124c5201fd91  ./README.md
5b13dc2d6db0a91db407a163b91d731c80f3768b2ec61f119a0b1910c093cc5f  ./metadata.json
3be1e89b810856039f8b0aae2d426a474ef63b15d46b2b13564400e91c00dbf9  ./plugins/__init__.py
a4a0e89ae6ae271e404d220462a24f143c1c3f4f0ada63c9c878edeb0a1d888a  ./plugins/cli.py
92c7a69a5b2ab8bb45b3d5cf0d3bdf6f897ad741cc19a50fc81275f4245b86ab  ./plugins/config.py
7db1339338d07707cfeb63bbdc28315c77cbed0cbb7bb7931d2996cf81723d4f  ./plugins/events.py
fa2ead3dc03bb4fd41af968169be760fc005bac2cd86a583c3a5d730cb4bc8aa  ./plugins/icon.png
882b8314f00ea7c9beaca9b3defe9586791aa453f2c04eb3c317c8fcf2851b93  ./plugins/options.py
e4e3efbaaa03f3111ee7e90607ffe58a4799042bc693cefbbbbac6f2ce02e55c  ./plugins/plugin.py
1c05a8a0ace172d1dabe6f02ced8053a5a9d17f7cbdc14b4bca5f067dc6e77e9  ./plugins/process.py
6d67ee587b98317e37e911999687f9194a527380b4e23d1ea0a4aca56f1cec23  ./plugins/thread.py
f02b3353de29331b1b740cc0bf9da11157bc9a9803f6ddb264e30b4ca8f1e6d1  ./plugins/transformations.csv
c897af57d4fd704be98064fdb5494e236c17dc88eca9c46b04198d9c8b9ab6d6  ./plugins/utils.py
5a928013c9b512969630f5a6643c95204e9b382fc22572a4178311fdf51bee3d  ./resources/icon.png
```
