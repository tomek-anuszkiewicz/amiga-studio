# Native Quick Save and Quick Load

Each case pauses the same synthetic guest, opens Developer Studio and leaves
a register edit pending. Clicking Game View must apply that edit before the
case invokes Quick Save. After the case changes the register and a Slow RAM
byte, Quick Load must start a new machine generation and restore both saved
values.

The Library case invokes the Library's normal game launch and checks register
D7. The diagnostic case starts a host session with the fixture ROM and checks
register A6. Both cases prepare their own settings and media in the reported
`.agent/tmp/e2e/` directory.

Run either case from the repository root on Windows with the MSVC Rust target.

```powershell
python tools/verify/verify.py test e2e run case native-library-quicksave
python tools/verify/verify.py test e2e run case native-diagnostic-quicksave
```
