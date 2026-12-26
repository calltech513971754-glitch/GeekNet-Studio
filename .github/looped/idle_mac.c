/* A program that does nothing with a sound card of a Mac but count what it loses there. So one can tell what the computer
   loses by itself from what the studio does.

       clang -O2 -Wall -framework CoreAudio -framework CoreFoundation -o idle idle_mac.c
       idle UID FRAMES        until its input is closed */

#include <CoreAudio/CoreAudio.h>
#include <stdio.h>
#include <stdlib.h>
#include <unistd.h>

static UInt32 frames;
static Float64 next;
static long calls, gaps, lost;

static OSStatus call(AudioObjectID card, const AudioTimeStamp *now, const AudioBufferList *in, const AudioTimeStamp *heard, AudioBufferList *out, const AudioTimeStamp *plays, void *more) {
    if (calls++ && plays->mSampleTime != next) gaps++, lost += plays->mSampleTime - next;
    next = plays->mSampleTime + frames;
    return 0;
}

int main(int count, char **words) {
    AudioObjectPropertyAddress asked = {kAudioHardwarePropertyTranslateUIDToDevice, kAudioObjectPropertyScopeGlobal, kAudioObjectPropertyElementMain};
    AudioObjectID card = kAudioObjectUnknown;
    AudioDeviceIOProcID own;
    UInt32 size = sizeof card;
    char byte;
    if (count != 3) return 2;
    CFStringRef name = CFStringCreateWithCString(NULL, words[1], kCFStringEncodingUTF8);
    frames = atoi(words[2]);
    OSStatus wrong = AudioObjectGetPropertyData(kAudioObjectSystemObject, &asked, sizeof name, &name, &size, &card);
    asked.mSelector = kAudioDevicePropertyBufferFrameSize;
    if (!wrong) wrong = AudioObjectSetPropertyData(card, &asked, 0, NULL, sizeof frames, &frames);
    if (!wrong) wrong = AudioDeviceCreateIOProcID(card, call, NULL, &own);
    if (!wrong) wrong = AudioDeviceStart(card, own);
    if (wrong) return fprintf(stderr, "no card: %d\n", (int)wrong), 1;
    while (read(STDIN_FILENO, &byte, 1) > 0) {}
    AudioDeviceStop(card, own);
    printf("%ld calls, %ld gaps, %ld frames lost\n", calls, gaps, lost);
    return 0;
}
