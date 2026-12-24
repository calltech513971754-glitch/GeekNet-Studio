"""What a channel does by itself at set times. The times are this computer's."""

import re
import time

from .store import PLAYER, Refused, choice, flag

# Those with True need to know what: a destination, a camera or scene, or a file.
ACTIONS = {"show": True, "play": False, "record": False, "live": True, "live-stop": False, "record-stop": False}
LIMIT = 100
LATE_MINUTES = 5        # after the computer was busy or asleep, older ones are skipped


def entry(request):
    """days: 0 is Sunday. With a date it happens once, on that day."""
    days, date = request.get("days"), request.get("date")
    if not isinstance(days, list) or any(isinstance(day, bool) or day not in range(7) for day in days):
        raise Refused("bad_request")
    if not isinstance(request.get("time"), str) or not re.fullmatch(r"([01]\d|2[0-3]):[0-5]\d", request["time"], re.ASCII):
        raise Refused("schedule_time")
    if date:
        try:
            time.strptime(date, "%Y-%m-%d")
        except (TypeError, ValueError):
            raise Refused("schedule_time") from None
    elif not days:
        raise Refused("schedule_days")
    action, target = choice(request.get("action"), ACTIONS), request.get("target") or ""
    if not isinstance(target, str) or not re.fullmatch(r"[a-z]\d+|" + PLAYER + "|", target, re.ASCII) or (ACTIONS[action] and not target):
        raise Refused("schedule_target")
    return {"on": flag(request.get("on")), "days": [] if date else sorted(set(days)), "date": date or "", "time": request["time"], "action": action, "target": target}


def due(entries, before, now):
    """Those whose minute began after `before` and until `now` (minutes since 1970), in a sensible
    order: a picture first, and only then the broadcast."""
    found = []
    for minute in range(max(before + 1, now - LATE_MINUTES + 1), now + 1):
        times = {(time.strftime("%H:%M", local), time.strftime("%Y-%m-%d", local), (local.tm_wday + 1) % 7) for local in _wall_times(minute)}
        found += sorted((item for item in entries if item["on"] and any(
                            item["time"] == clock and (item["date"] == date if item["date"] else day in item["days"]) for clock, date, day in times)),
                        key=lambda item: list(ACTIONS).index(item["action"]))
    return found


def _wall_times(minute):
    """What clocks on the wall show in this minute. When the clock is moved forward, the times that it
    skips count now. When it is moved back, the times that come again do not count again."""
    now, before = time.localtime(minute * 60), time.localtime((minute - 1) * 60)
    skipped = (now.tm_gmtoff - before.tm_gmtoff) // 60
    if skipped > 0:
        return [*(time.gmtime((minute - 1 + step) * 60 + before.tm_gmtoff) for step in range(1, skipped + 1)), now]
    repeated = (time.localtime((minute - 180) * 60).tm_gmtoff - now.tm_gmtoff) // 60
    if repeated > 0 and time.localtime((minute - repeated) * 60)[:5] == now[:5]:
        return []
    return [now]
