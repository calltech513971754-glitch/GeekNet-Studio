"""Only for a while: another program at this Mac, whose plugs are there until somebody ends it."""
import sys

sys.path.insert(0, "recording-studio/tests")
from test_midi import CoreMidi

plugs = CoreMidi()
plugs.put_in()
print("in", flush=True)
sys.stdin.read()
