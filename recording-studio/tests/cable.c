/* For soundcard.py: holds one end of the kernel's sound cable in one form, and sends back what comes in. The other end
   is then a card that knows only this form, as a real one does.

       cable CARD FORMAT CHANNELS RATE */

#include <alsa/asoundlib.h>
#include <sched.h>

static snd_pcm_t *begin(const char *card, snd_pcm_stream_t way, snd_pcm_format_t format, int channels, int rate) {
    snd_pcm_t *pcm;
    int error = snd_pcm_open(&pcm, card, way, 0);
    if (!error) error = snd_pcm_set_params(pcm, format, SND_PCM_ACCESS_RW_INTERLEAVED, channels, rate, 0, 40000);
    if (!error) error = snd_pcm_prepare(pcm);
    if (error) {
        printf("cable: %s\n", snd_strerror(error));
        exit(1);
    }
    return pcm;
}

int main(int count, char **words) {
    if (count != 5) return 2;
    snd_pcm_format_t format = snd_pcm_format_value(words[2]);
    int channels = atoi(words[3]), rate = atoi(words[4]);
    snd_pcm_t *out = begin(words[1], SND_PCM_STREAM_PLAYBACK, format, channels, rate);
    snd_pcm_t *in = begin(words[1], SND_PCM_STREAM_CAPTURE, format, channels, rate);
    sched_setscheduler(0, SCHED_FIFO, &(struct sched_param){50});      /* a real card is never late; the studio's threads have 70 */
    char *silence = calloc(1024, snd_pcm_frames_to_bytes(in, 1)), *sound = calloc(128, snd_pcm_frames_to_bytes(in, 1));
    printf("cable: %s, %d channels\n", snd_pcm_format_name(format), channels);
    fflush(stdout);
    snd_pcm_writei(out, silence, 1024);
    snd_pcm_start(in);
    for (;;) {
        snd_pcm_sframes_t some = snd_pcm_readi(in, sound, 128);
        if (some < 0) {
            snd_pcm_recover(in, some, 1);
            snd_pcm_start(in);
        } else if ((some = snd_pcm_writei(out, sound, some)) < 0) {
            snd_pcm_recover(out, some, 1);
            snd_pcm_writei(out, silence, 1024);
        }
    }
}
