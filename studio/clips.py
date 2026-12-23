"""Short clips: a part of a recording, or what was just on air, as it is or upright for a phone."""

import subprocess

from .media import REPLAY_SECONDS, ffmpeg

SHAPES = ("wide", "tall", "tall_whole")
MAX_SECONDS = 180           # the longest that YouTube takes as a Short
LAST_SECONDS = (15, 30, REPLAY_SECONDS)


def make(source, start, seconds, shape, height, target):
    """start: seconds from the beginning, or None for the end. Slower on purpose, so a broadcast that
    runs at the same time is not disturbed."""
    width, tall = height, height * 16 // 9      # upright: 720 x 1280 or 1080 x 1920
    filters = {
        "wide": "[0:v]null[v]",
        "tall": f"[0:v]crop=ih*9/16:ih,scale={width}:{tall},setsar=1[v]",
        "tall_whole": f"[0:v]split[a][b];[a]scale={width // 4}:{tall // 4}:force_original_aspect_ratio=increase,crop={width // 4}:{tall // 4},"
                      f"boxblur=8,scale={width}:{tall}[back];[b]scale={width}:-2[front];[back][front]overlay=0:(H-h)/2,setsar=1[v]",
    }[shape]
    place = ["-sseof", -seconds] if start is None else ["-ss", start]
    command = ffmpeg(*place, "-t", seconds, "-i", source, "-filter_complex", filters, "-map", "[v]", "-map", "0:a?",
                     "-c:v", "libx264", "-preset", "veryfast", "-crf", 20, "-pix_fmt", "yuv420p", "-threads", 2,
                     "-c:a", "aac", "-b:a", "160k", "-movflags", "+faststart", "-f", "mp4", target)
    subprocess.run(["nice", "-n", "15", *command], stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
                   timeout=1800, check=True)
