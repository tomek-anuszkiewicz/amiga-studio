# Capture test inputs

Each capture test that needs filesystem inputs uses its unittest ID to restore
its starting tree from [capture-repositories.zip](capture-repositories.zip).
The archive also contains four shared Git starting trees. Case descriptions
list which directories must exist even when empty, which values depend on the
temporary root and which files have identical contents. The test runner restores
these inputs in each worker. Use the generator to create a case's starting state.
Keep the actions under test, including later file writes and retries, in the test.

Run the generator from the repository root when changing a case's starting
state, a published capture service file, the service file list, or the root
ignore rules. Pass an output path to write a separate archive for comparison.

~~~text
python tools/telemetry/tests/fixtures/build_capture_repositories.py
python tools/telemetry/tests/fixtures/build_capture_repositories.py <output.zip>
~~~

The generator uses disposable Git trees and synthetic credentials. To add a
fixture, identify the last filesystem state before the observed behavior and
update the recipe for that unittest method. Preserve binary files as bytes.
Declare the path values that need to follow the test directory, and update any
dependent digests only after those paths are known.

[flat-installed-snapshot.zip](flat-installed-snapshot.zip) holds the eleven
saved files and synthetic settings archived from commit `1b6ae3c`. Keep its
original bytes and file order. Tests also restore those bytes into a disposable
installation, point the settings at the test's paths and compute the expected
revision using the original file order.

[synthetic-pre-rest-snapshot.zip](synthetic-pre-rest-snapshot.zip) freezes the
ten original filenames by omitting `control.py` from that flat snapshot and
using separate synthetic settings. The flat reader from `1b6ae3c` supplied its
fixed revision ID. The test stops at the Docker transport, where it inspects the
command and request for a verified Receiver. The archive-based data layout cases
use the eleven-file HTTP snapshot with runtime bind mounts removed from its
Compose manifest. Keep both frozen inputs independent of current published sources.
