"""Speech to text in a process of its own, for captions.py: recognizer.py LIBRARIES MODEL LANGUAGE THREADS

Standard input: pieces of sound, each one a 32-bit count and so many 32-bit float samples, mono, 16000
a second. A count below 0 means: forget what was said until now. Standard output: a line of JSON whenever
there is something new: {"text": the sentence until now}, or {"mark": that number} after forgetting.
It calls sherpa-onnx (https://github.com/k2-fsa/sherpa-onnx, Apache 2.0) through its C functions."""

import ctypes
import json
import struct
import sys
from ctypes import POINTER, Structure, c_char_p, c_float, c_int32, c_void_p
from pathlib import Path

RATE = 16000


def structure(*fields):
    return type("Part", (Structure,), {"_fields_": fields})


# As in c-api.h of the version that captions.py downloads. Everything that is not set is 0.
Transducer = structure(("encoder", c_char_p), ("decoder", c_char_p), ("joiner", c_char_p))
Model = structure(("transducer", Transducer), ("paraformer", c_char_p * 2), ("zipformer2_ctc", c_char_p), ("tokens", c_char_p),
                  ("num_threads", c_int32), ("provider", c_char_p), ("debug", c_int32), ("model_type", c_char_p), ("modeling_unit", c_char_p),
                  ("bpe_vocab", c_char_p), ("tokens_buf", c_char_p), ("tokens_buf_size", c_int32), ("nemo_ctc", c_char_p), ("t_one_ctc", c_char_p),
                  ("kaldi", c_char_p))
Config = structure(("sample_rate", c_int32), ("feature_dim", c_int32), ("model", Model), ("decoding_method", c_char_p), ("max_active_paths", c_int32),
                   ("enable_endpoint", c_int32), ("rule1", c_float), ("rule2", c_float), ("rule3", c_float), ("hotwords_file", c_char_p),
                   ("hotwords_score", c_float), ("graph", c_char_p), ("max_active", c_int32), ("rule_fsts", c_char_p), ("rule_fars", c_char_p),
                   ("blank_penalty", c_float), ("hotwords_buf", c_char_p), ("hotwords_buf_size", c_int32), ("homophones", c_char_p * 3))
Result = structure(("text", c_char_p))


def load(folder):
    ctypes.CDLL(str(folder / "libonnxruntime.so"), ctypes.RTLD_GLOBAL)
    library = ctypes.CDLL(str(folder / "libsherpa-onnx-c-api.so"))
    pointer = c_void_p
    for name, result, *arguments in (
            ("CreateOnlineRecognizer", pointer, POINTER(Config)), ("CreateOnlineStream", pointer, pointer),
            ("OnlineStreamSetOption", None, pointer, c_char_p, c_char_p), ("OnlineStreamAcceptWaveform", None, pointer, c_int32, c_char_p, c_int32),
            ("IsOnlineStreamReady", c_int32, pointer, pointer), ("DecodeOnlineStream", None, pointer, pointer),
            ("GetOnlineStreamResult", POINTER(Result), pointer, pointer), ("DestroyOnlineRecognizerResult", None, POINTER(Result)),
            ("OnlineStreamIsEndpoint", c_int32, pointer, pointer), ("OnlineStreamReset", None, pointer, pointer)):
        function = getattr(library, "SherpaOnnx" + name)
        function.restype, function.argtypes = result, arguments
    return library


def main(libraries, model, language, threads):
    library, name = load(Path(libraries)), lambda part: str(Path(model) / part).encode()
    config = Config(sample_rate=RATE, feature_dim=80, decoding_method=b"greedy_search", enable_endpoint=1,
                    rule1=2.4, rule2=0.9, rule3=25)         # seconds: silence without words, silence after words, the longest sentence
    config.model.transducer = Transducer(name("encoder.onnx"), name("decoder.onnx"), name("joiner.onnx"))
    config.model.tokens, config.model.num_threads, config.model.provider = name("tokens.txt"), int(threads), b"cpu"
    recognizer = library.SherpaOnnxCreateOnlineRecognizer(ctypes.byref(config))
    if not recognizer:
        return 1
    stream = library.SherpaOnnxCreateOnlineStream(recognizer)
    library.SherpaOnnxOnlineStreamSetOption(stream, b"language", language.encode())
    print("ready", flush=True)
    before, source = "", sys.stdin.buffer
    while len(head := source.read(4)) == 4:
        count, = struct.unpack("<i", head)
        if count > RATE * 60:
            return 2
        if count <= 0:
            library.SherpaOnnxOnlineStreamReset(recognizer, stream)
            before = ""
            print(json.dumps({"mark": -count}), flush=True)
            continue
        library.SherpaOnnxOnlineStreamAcceptWaveform(stream, RATE, source.read(count * 4), count)
        while library.SherpaOnnxIsOnlineStreamReady(recognizer, stream):
            library.SherpaOnnxDecodeOnlineStream(recognizer, stream)
        result = library.SherpaOnnxGetOnlineStreamResult(recognizer, stream)
        text = (result.contents.text or b"").decode(errors="replace").strip()
        library.SherpaOnnxDestroyOnlineRecognizerResult(result)
        if text != before:
            print(json.dumps({"text": text}), flush=True)
        before = text
        if library.SherpaOnnxOnlineStreamIsEndpoint(recognizer, stream):
            library.SherpaOnnxOnlineStreamReset(recognizer, stream)
            before = ""
    return 0


if __name__ == "__main__":
    sys.exit(main(*sys.argv[1:]))
