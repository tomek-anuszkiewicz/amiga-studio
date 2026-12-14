"""Build and run the native Floppy FPS floppy benchmark."""

import json

from ...execution import SAMPLE_TIMEOUT, build_native, command


def build_example(*, provisional_profiles=None, training=None):
    return build_native("machine_loop", "example", "floppy_fps",
                        provisional_profiles=provisional_profiles, training=training)


def measure(executable, workload, *, env=None):
    return json.loads(command([str(executable), workload, "--peak"], env=env,
                              timeout=SAMPLE_TIMEOUT, windows_process_tree=True))
