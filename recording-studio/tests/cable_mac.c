/* For looped.py: a sound card of software for a Mac, which macOS loads like the driver of any card. What is played comes
   back on its input, as through a cable, and as much later as the card says that its two ways take: so it is with a real
   card, whose converters need their time.

       clang -bundle -framework CoreAudio -framework CoreFoundation -o cable cable_mac.c */

#include <CoreAudio/AudioServerPlugIn.h>
#include <dispatch/dispatch.h>
#include <mach/mach_time.h>
#include <pthread.h>
#include <stdbool.h>
#include <string.h>

enum { DRIVER = kAudioObjectPlugInObject, CARD, HEARS, PLAYS };     /* what macOS knows of it */
enum { CHANNELS = 8, RING = 1 << 16, PERIOD = 1 << 14 };
enum { OUT, IN };
/* In frames: how late a side of the card is, how late its stream is besides, and how far macOS has to stay ahead of it. */
static const UInt32 CARD_LATE[] = {71, 43}, STREAM_LATE[] = {11, 5}, AHEAD[] = {97, 59};
static const SInt64 WAY = 71 + 11 + 43 + 5;
static const Float64 RATES[] = {44100, 48000, 96000};

static AudioServerPlugInHostRef host;
static pthread_mutex_t lock = PTHREAD_MUTEX_INITIALIZER;
static Float64 rate = 48000;
static UInt32 users;
static UInt64 began;
static Float32 ring[RING][CHANNELS];
static SInt64 there[RING];      /* which frame lies at a place of the ring */

static AudioServerPlugInDriverInterface table, *driver = &table;

static AudioStreamBasicDescription form(Float64 rate) {
    return (AudioStreamBasicDescription){rate, kAudioFormatLinearPCM, kAudioFormatFlagIsFloat | kAudioFormatFlagsNativeEndian | kAudioFormatFlagIsPacked, 4 * CHANNELS, 1, 4 * CHANNELS, CHANNELS, 32, 0};
}

static OSStatus say(const void *what, UInt32 length, UInt32 room, UInt32 *size, void *data) {
    if (data) memcpy(data, what, length = length < room ? length : room);
    *size = length;
    return 0;
}
#define SAY(type, ...) do { type said[] = {__VA_ARGS__}; return say(said, sizeof said, room, size, data); } while (0)
#define NOTHING return say("", 0, room, size, data)

/* Everything that the card tells of itself. Without data only how long the answer is. */
static OSStatus tell(AudioObjectID object, const AudioObjectPropertyAddress *asked, const void *more, UInt32 room, UInt32 *size, void *data) {
    int side = object == HEARS || asked->mScope == kAudioObjectPropertyScopeInput ? IN : OUT;
    bool whole = asked->mScope == kAudioObjectPropertyScopeGlobal;
    if (object < DRIVER || object > PLAYS) return kAudioHardwareBadObjectError;
    switch (asked->mSelector) {
    case kAudioObjectPropertyBaseClass: SAY(AudioClassID, kAudioObjectClassID);
    case kAudioObjectPropertyClass: SAY(AudioClassID, object == DRIVER ? kAudioPlugInClassID : object == CARD ? kAudioDeviceClassID : kAudioStreamClassID);
    case kAudioObjectPropertyOwner: SAY(AudioObjectID, object == DRIVER ? kAudioObjectUnknown : object == CARD ? DRIVER : CARD);
    case kAudioObjectPropertyManufacturer: SAY(CFStringRef, CFSTR("Tests"));
    }
    if (object == DRIVER) switch (asked->mSelector) {
    case kAudioObjectPropertyOwnedObjects:
    case kAudioPlugInPropertyDeviceList: SAY(AudioObjectID, CARD);
    case kAudioPlugInPropertyTranslateUIDToDevice: SAY(AudioObjectID, more && CFEqual(*(const CFStringRef *)more, CFSTR("geeknet.test.cable")) ? CARD : kAudioObjectUnknown);
    case kAudioPlugInPropertyBoxList: NOTHING;
    case kAudioPlugInPropertyTranslateUIDToBox: SAY(AudioObjectID, kAudioObjectUnknown);
    case kAudioPlugInPropertyResourceBundle: SAY(CFStringRef, CFSTR(""));
    }
    if (object == CARD) switch (asked->mSelector) {
    case kAudioObjectPropertyName: SAY(CFStringRef, CFSTR("Test cable"));
    case kAudioDevicePropertyDeviceUID: SAY(CFStringRef, CFSTR("geeknet.test.cable"));
    case kAudioDevicePropertyModelUID: SAY(CFStringRef, CFSTR("geeknet.test.cable.model"));
    case kAudioObjectPropertyOwnedObjects:
    case kAudioDevicePropertyStreams:
        if (whole) SAY(AudioObjectID, HEARS, PLAYS);
        SAY(AudioObjectID, side == IN ? HEARS : PLAYS);
    case kAudioObjectPropertyControlList: NOTHING;
    case kAudioDevicePropertyTransportType: SAY(UInt32, kAudioDeviceTransportTypeVirtual);
    case kAudioDevicePropertyRelatedDevices: SAY(AudioObjectID, CARD);
    case kAudioDevicePropertyClockDomain: SAY(UInt32, 0);
    case kAudioDevicePropertyDeviceIsAlive: SAY(UInt32, 1);
    case kAudioDevicePropertyDeviceIsRunning: SAY(UInt32, users > 0);
    case kAudioDevicePropertyDeviceCanBeDefaultDevice:
    case kAudioDevicePropertyDeviceCanBeDefaultSystemDevice: SAY(UInt32, 1);
    case kAudioDevicePropertyIsHidden: SAY(UInt32, 0);
    case kAudioDevicePropertyLatency: SAY(UInt32, CARD_LATE[side]);
    case kAudioDevicePropertySafetyOffset: SAY(UInt32, AHEAD[side]);
    case kAudioDevicePropertyNominalSampleRate: SAY(Float64, rate);
    case kAudioDevicePropertyAvailableNominalSampleRates: SAY(AudioValueRange, {RATES[0], RATES[0]}, {RATES[1], RATES[1]}, {RATES[2], RATES[2]});
    case kAudioDevicePropertyPreferredChannelsForStereo: SAY(UInt32, 1, 2);
    case kAudioDevicePropertyZeroTimeStampPeriod: SAY(UInt32, PERIOD);
    }
    if (object == HEARS || object == PLAYS) switch (asked->mSelector) {
    case kAudioObjectPropertyOwnedObjects: NOTHING;
    case kAudioStreamPropertyIsActive: SAY(UInt32, 1);
    case kAudioStreamPropertyDirection: SAY(UInt32, side == IN);
    case kAudioStreamPropertyTerminalType: SAY(UInt32, side == IN ? kAudioStreamTerminalTypeMicrophone : kAudioStreamTerminalTypeSpeaker);
    case kAudioStreamPropertyStartingChannel: SAY(UInt32, 1);
    case kAudioStreamPropertyLatency: SAY(UInt32, STREAM_LATE[side]);
    case kAudioStreamPropertyVirtualFormat:
    case kAudioStreamPropertyPhysicalFormat: SAY(AudioStreamBasicDescription, form(rate));
    case kAudioStreamPropertyAvailableVirtualFormats:
    case kAudioStreamPropertyAvailablePhysicalFormats:
        SAY(AudioStreamRangedDescription, {form(RATES[0]), {RATES[0], RATES[0]}}, {form(RATES[1]), {RATES[1], RATES[1]}}, {form(RATES[2]), {RATES[2], RATES[2]}});
    }
    return kAudioHardwareUnknownPropertyError;
}

static Boolean has(AudioServerPlugInDriverRef self, AudioObjectID object, pid_t who, const AudioObjectPropertyAddress *asked) {
    UInt32 size;
    return !tell(object, asked, NULL, 0, &size, NULL);
}

static OSStatus length(AudioServerPlugInDriverRef self, AudioObjectID object, pid_t who, const AudioObjectPropertyAddress *asked, UInt32 count, const void *more, UInt32 *size) {
    return tell(object, asked, count ? more : NULL, 0, size, NULL);
}

static OSStatus get(AudioServerPlugInDriverRef self, AudioObjectID object, pid_t who, const AudioObjectPropertyAddress *asked, UInt32 count, const void *more, UInt32 room, UInt32 *size, void *data) {
    return tell(object, asked, count ? more : NULL, room, size, data);
}

static bool can_change(AudioObjectID object, const AudioObjectPropertyAddress *asked) {
    if (object == CARD) return asked->mSelector == kAudioDevicePropertyNominalSampleRate;
    return (object == HEARS || object == PLAYS) && (asked->mSelector == kAudioStreamPropertyVirtualFormat || asked->mSelector == kAudioStreamPropertyPhysicalFormat);
}

static OSStatus settable(AudioServerPlugInDriverRef self, AudioObjectID object, pid_t who, const AudioObjectPropertyAddress *asked, Boolean *can) {
    *can = can_change(object, asked);
    return has(self, object, who, asked) ? 0 : kAudioHardwareUnknownPropertyError;
}

/* Only the rate can change. macOS stops the sound for it, and comes back with the number in changed(). */
static OSStatus set(AudioServerPlugInDriverRef self, AudioObjectID object, pid_t who, const AudioObjectPropertyAddress *asked, UInt32 count, const void *more, UInt32 size, const void *data) {
    if (!can_change(object, asked)) return kAudioHardwareUnsupportedOperationError;
    Float64 wanted = object == CARD ? *(const Float64 *)data : ((const AudioStreamBasicDescription *)data)->mSampleRate;
    if (wanted != RATES[0] && wanted != RATES[1] && wanted != RATES[2]) return kAudioDeviceUnsupportedFormatError;
    if (wanted != rate) dispatch_async(dispatch_get_global_queue(QOS_CLASS_DEFAULT, 0), ^{ host->RequestDeviceConfigurationChange(host, CARD, (UInt64)wanted, NULL); });
    return 0;
}

static OSStatus changed(AudioServerPlugInDriverRef self, AudioObjectID object, UInt64 wanted, void *more) {
    pthread_mutex_lock(&lock);
    rate = wanted;
    pthread_mutex_unlock(&lock);
    return 0;
}

static OSStatus start(AudioServerPlugInDriverRef self, AudioObjectID object, UInt32 client) {
    pthread_mutex_lock(&lock);
    if (!users++) {
        for (int place = 0; place < RING; place++) there[place] = INT64_MIN;
        began = mach_absolute_time();
    }
    pthread_mutex_unlock(&lock);
    return 0;
}

static OSStatus stop(AudioServerPlugInDriverRef self, AudioObjectID object, UInt32 client) {
    pthread_mutex_lock(&lock);
    if (users) users--;
    pthread_mutex_unlock(&lock);
    return 0;
}

/* The clock of the card: when the last whole period of it began. */
static OSStatus clock_now(AudioServerPlugInDriverRef self, AudioObjectID object, UInt32 client, Float64 *frame, UInt64 *time, UInt64 *seed) {
    mach_timebase_info_data_t base;
    mach_timebase_info(&base);
    Float64 period = 1e9 * base.denom / base.numer / rate * PERIOD;
    UInt64 rounds = (mach_absolute_time() - began) / period;
    *frame = (Float64)rounds * PERIOD;
    *time = began + (UInt64)(rounds * period);
    *seed = 1;
    return 0;
}

static OSStatus will(AudioServerPlugInDriverRef self, AudioObjectID object, UInt32 client, UInt32 operation, Boolean *does, Boolean *in_place) {
    *does = operation == kAudioServerPlugInIOOperationReadInput || operation == kAudioServerPlugInIOOperationWriteMix;
    *in_place = true;
    return 0;
}

static OSStatus around(AudioServerPlugInDriverRef self, AudioObjectID object, UInt32 client, UInt32 operation, UInt32 frames, const AudioServerPlugInIOCycleInfo *cycle) {
    return 0;
}

static OSStatus work(AudioServerPlugInDriverRef self, AudioObjectID object, AudioObjectID stream, UInt32 client, UInt32 operation, UInt32 frames, const AudioServerPlugInIOCycleInfo *cycle, void *sound, void *other) {
    Float32(*samples)[CHANNELS] = sound;
    bool plays = operation == kAudioServerPlugInIOOperationWriteMix;
    SInt64 first = plays ? (SInt64)cycle->mOutputTime.mSampleTime : (SInt64)cycle->mInputTime.mSampleTime - WAY;
    for (UInt32 index = 0; index < frames; index++) {
        SInt64 frame = first + index, place = frame & (RING - 1);
        if (plays) {
            memcpy(ring[place], samples[index], sizeof ring[place]);
            there[place] = frame;
        } else if (there[place] == frame) {
            memcpy(samples[index], ring[place], sizeof ring[place]);
        } else {
            memset(samples[index], 0, sizeof ring[place]);
        }
    }
    return 0;
}

static HRESULT query(void *self, REFIID what, LPVOID *found) {
    *found = &driver;
    return 0;
}

static ULONG hold(void *self) {
    return 1;
}

static OSStatus begin(AudioServerPlugInDriverRef self, AudioServerPlugInHostRef from) {
    host = from;
    return 0;
}

static OSStatus no_more(AudioServerPlugInDriverRef self, CFDictionaryRef about, const AudioServerPlugInClientInfo *who, AudioObjectID *made) {
    return kAudioHardwareUnsupportedOperationError;
}

static OSStatus none(AudioServerPlugInDriverRef self, AudioObjectID object) {
    return kAudioHardwareUnsupportedOperationError;
}

static OSStatus client(AudioServerPlugInDriverRef self, AudioObjectID object, const AudioServerPlugInClientInfo *who) {
    return 0;
}

static OSStatus as_it_was(AudioServerPlugInDriverRef self, AudioObjectID object, UInt64 wanted, void *more) {
    return 0;
}

static AudioServerPlugInDriverInterface table = {
    NULL, query, hold, hold, begin, no_more, none, client, client, changed, as_it_was, has, settable, length, get, set, start, stop, clock_now, will, around, work, around,
};

/* The name stands in the driver's Info.plist. */
__attribute__((visibility("default"))) void *make(CFAllocatorRef allocator, CFUUIDRef kind) {
    return CFEqual(kind, kAudioServerPlugInTypeUUID) ? &driver : NULL;
}
