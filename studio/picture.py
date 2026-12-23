"""Composing pictures. A picture is a yuv420p (I420, BT.709, limited range) numpy
array of shape (height * 3 / 2, width), the same layout ffmpeg reads and writes."""

import base64
import math
import os
from functools import lru_cache

import cv2
import numpy as np
from PIL import Image, ImageDraw, ImageFont, ImageOps

cv2.setNumThreads(1)    # each channel is drawn in a thread of its own

FONTS = (
    "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",
    "/usr/share/fonts/dejavu-sans-fonts/DejaVuSans-Bold.ttf",
    "/usr/share/fonts/TTF/DejaVuSans-Bold.ttf",
)

# BT.709 limited range to BGR
TO_BGR = np.array([
    [1.1644, 2.1124, 0.0, -16 * 1.1644 - 128 * 2.1124],
    [1.1644, -0.2132, -0.5329, -16 * 1.1644 + 128 * (0.2132 + 0.5329)],
    [1.1644, 0.0, 1.7927, -16 * 1.1644 - 128 * 1.7927],
], dtype=np.float32)
# RGB to it, before adding 16 and 128
FROM_RGB = np.array([[0.1826, 0.6142, 0.0620], [-0.1006, -0.3386, 0.4392],
                     [0.4392, -0.3989, -0.0403]], dtype=np.float32)


def blank(width, height, luma=16):
    picture = np.full((height * 3 // 2, width), 128, np.uint8)
    picture[:height] = luma
    return picture


def size_of(picture):
    return picture.shape[1], picture.shape[0] * 2 // 3


def planes(picture):
    """Views of the Y, U and V planes."""
    width, height = size_of(picture)
    chroma = picture[height:].reshape(2, height // 2, width // 2)
    return picture[:height], chroma[0], chroma[1]


def even(number):
    return int(number) // 2 * 2


def paste(target, source, x, y, width, height):
    for index, (to_plane, from_plane) in enumerate(zip(planes(target), planes(source))):
        shift = 1 if index else 0
        size = (width >> shift, height >> shift)
        if from_plane.shape != (size[1], size[0]):
            from_plane = cv2.resize(from_plane, size, interpolation=cv2.INTER_AREA)
        to_plane[y >> shift:(y >> shift) + size[1], x >> shift:(x >> shift) + size[0]] = from_plane


def resized(picture, width, height):
    if size_of(picture) == (width, height):
        return picture
    result = blank(width, height)
    paste(result, picture, 0, 0, width, height)
    return result


def cover(picture, areas, style):
    """Hide parts of a picture, in place. areas: (x, y, width, height) as shares of the picture.
    What is under a blurred area is averaged into a few large blocks, so nothing brings it back."""
    width, height = size_of(picture)
    block = max(8, height // 18)
    for left, top, across, down in areas:
        x, y = even(left * width), even(top * height)
        right, bottom = min(width, even(math.ceil((left + across) * width) + 1)), min(height, even(math.ceil((top + down) * height) + 1))
        columns, rows = max(1, (right - x) // block), max(1, (bottom - y) // block)
        for index, (plane, dark) in enumerate(zip(planes(picture), (24, 128, 128))):
            shift = 1 if index else 0
            area = plane[y >> shift:bottom >> shift, x >> shift:right >> shift]
            if style == "cover":
                area[:] = dark
            else:
                few = cv2.resize(area, (columns, rows), interpolation=cv2.INTER_AREA)
                area[:] = cv2.resize(few, area.shape[::-1], interpolation=cv2.INTER_LINEAR)
    return picture


def grid_cells(count, width, height):
    columns = math.ceil(math.sqrt(count))
    rows = math.ceil(count / columns)
    # Cells keep the canvas proportions, so pictures are never stretched.
    cell_width, cell_height = even(width / columns), even(height / columns)
    top = even((height - rows * cell_height) / 2)
    cells = []
    for index in range(count):
        row, column = divmod(index, columns)
        in_row = min(columns, count - row * columns)
        left = even((width - in_row * cell_width) / 2)
        cells.append((left + column * cell_width, top + row * cell_height, cell_width, cell_height))
    return cells


def grid(pictures, width, height):
    result = blank(width, height)
    for picture, cell in zip(pictures, grid_cells(len(pictures), width, height)):
        paste(result, picture, *cell)
    return result


def picture_in_picture(main, inset, width, height):
    result = resized(main, width, height).copy()
    inset_width, inset_height = even(width * 0.28), even(height * 0.28)
    margin = even(height * 0.05)
    x, y = even(width - inset_width - margin), margin
    border = max(2, even(height / 240))
    luma, chroma_u, chroma_v = planes(result)
    luma[y - border:y + inset_height + border, x - border:x + inset_width + border] = 235
    for chroma in (chroma_u, chroma_v):
        chroma[(y - border) // 2:(y + inset_height + border) // 2,
               (x - border) // 2:(x + inset_width + border) // 2] = 128
    paste(result, inset, x, y, inset_width, inset_height)
    return result


def mix(first, second, amount):
    return cv2.addWeighted(first, 1 - amount, second, amount, 0)


def wipe(first, second, amount):
    width, _ = size_of(first)
    edge = even(width * amount)
    result = first.copy()
    for index, (to_plane, from_plane) in enumerate(zip(planes(result), planes(second))):
        cut = edge // 2 if index else edge
        to_plane[:, :cut] = from_plane[:, :cut]
    return result


def jpeg(picture, width, height, quality=75):
    luma, chroma_u, chroma_v = planes(resized(picture, width, height))
    upscale = lambda plane: cv2.resize(plane, (width, height), interpolation=cv2.INTER_LINEAR)
    bgr = cv2.transform(cv2.merge([luma, upscale(chroma_u), upscale(chroma_v)]), TO_BGR)
    return cv2.imencode(".jpg", bgr, [cv2.IMWRITE_JPEG_QUALITY, quality])[1].tobytes()


def qr_code(content):
    code = cv2.copyMakeBorder(cv2.QRCodeEncoder_create().encode(content), 2, 2, 2, 2,
                              cv2.BORDER_CONSTANT, value=255)
    code = cv2.resize(code, None, fx=6, fy=6, interpolation=cv2.INTER_NEAREST)
    return "data:image/png;base64," + base64.b64encode(cv2.imencode(".png", code)[1]).decode()


# ---------------------------------------------------------------- text and logos

@lru_cache(maxsize=32)
def font(size):
    for path in FONTS:
        if os.path.exists(path):
            return ImageFont.truetype(path, size)
    return ImageFont.load_default(size)


class Overlay:
    """Something ready to blend into a picture."""

    def __init__(self, alpha, luma, chroma_u, chroma_v):
        """alpha: 0 to 1. The colours are full size, limited range and already times alpha."""
        self.height, self.width = alpha.shape
        half = lambda plane: cv2.resize(plane, (self.width // 2, self.height // 2),
                                        interpolation=cv2.INTER_AREA)
        # For each plane: the share of the picture that is kept, and what is added.
        self.layers = [(1 - alpha, luma)] + [(half(1 - alpha), half(chroma)) for chroma in (chroma_u, chroma_v)]

    def draw(self, picture, x, y):
        """Blend in place; whatever falls outside the picture is cut off."""
        width, height = size_of(picture)
        x, y = max(0, even(x)), max(0, even(y))
        for index, (plane, (keep, add)) in enumerate(zip(planes(picture), self.layers)):
            shift = 1 if index else 0
            rows = min(keep.shape[0], (height - y) >> shift)
            columns = min(keep.shape[1], (width - x) >> shift)
            if rows <= 0 or columns <= 0:
                return
            area = plane[y >> shift:(y >> shift) + rows, x >> shift:(x >> shift) + columns]
            area[:] = area * keep[:rows, :columns] + add[:rows, :columns]


def logo(image, max_width, max_height, plate=False):
    """An RGBA image as an overlay that fits the box; on a white plate if asked."""
    scale = min(max_width / image.width, max_height / image.height)
    width, height = (max(2, even(side * scale)) for side in image.size)
    # Transparent pixels must not bleed their hidden colour into the edges.
    image = image.convert("RGBa").resize((width, height), Image.LANCZOS)
    if plate:
        margin = even(height * 0.25)
        board = Image.new("L", ((width + margin * 2) * 4, (height + margin * 2) * 4), 0)
        ImageDraw.Draw(board).rounded_rectangle((0, 0, board.width - 1, board.height - 1), margin * 4, fill=255)
        board = board.resize((board.width // 4, board.height // 4), Image.LANCZOS)
        whole = Image.merge("RGBa", (board,) * 4)
        layer = Image.new("RGBa", whole.size)
        layer.paste(image, (margin, margin))
        over = np.asarray(layer, np.float32)
        pixels = over + np.asarray(whole, np.float32) * (1 - over[..., 3:] / 255)
    else:
        pixels = np.asarray(image, np.float32)
    alpha = pixels[..., 3] / 255
    luma, chroma_u, chroma_v = cv2.split(cv2.transform(pixels[..., :3], FROM_RGB))
    return Overlay(alpha, luma + 16 * alpha, chroma_u + 128 * alpha, chroma_v + 128 * alpha)


class Sprite(Overlay):
    """Light text on a translucent dark box."""

    def __init__(self, lines):
        """lines: a list of (text, font size)."""
        probe = ImageDraw.Draw(Image.new("L", (1, 1)))
        padding = max(4, lines[0][1] // 3)
        boxes = [probe.textbbox((0, 0), text, font=font(size)) for text, size in lines]
        heights = [round(size * 1.3) for _, size in lines]
        width = even(max(box[2] for box in boxes) + padding * 2 + 1)
        text_layer = Image.new("L", (width, even(sum(heights) + padding + 1)), 0)
        draw = ImageDraw.Draw(text_layer)
        top = padding // 2
        for (text, size), box, height in zip(lines, boxes, heights):
            # Hebrew and Arabic lines start at the right edge.
            left = width - padding - box[2] if starts_rtl(text) else padding
            draw.text((left, top), text, fill=255, font=font(size))
            top += height
        ink = np.asarray(text_layer, np.float32) / 255
        box_alpha = 0.55
        alpha = ink + (1 - ink) * box_alpha
        super().__init__(alpha, ink * 235 + (1 - ink) * box_alpha * 16, alpha * 128, alpha * 128)


def starts_rtl(text):
    for character in text:
        if "\u0590" <= character <= "\u08ff":
            return True
        if character.isalpha():
            return False
    return False


def shorten(text, size, max_width):
    if font(size).getlength(text) <= max_width:
        return text
    while text and font(size).getlength(text + "…") > max_width:
        text = text[:-1]
    return text + "…"


@lru_cache(maxsize=64)
def label(text, size, max_width):
    return Sprite([(shorten(text, size, max_width), size)])


@lru_cache(maxsize=8)
def lower_third(title, subtitle, height, max_width):
    size = max(12, height // 18)
    small = max(10, height // 28)
    lines = [(shorten(title, size, max_width), size)] if title else []
    if subtitle:
        lines.append((shorten(subtitle, small, max_width), small))
    return Sprite(lines)


@lru_cache(maxsize=4)
def captions(lines, height, max_width):
    size = max(12, height // 20)
    return Sprite([(shorten(line, size, max_width), size) for line in lines])


KEY_COLORS = {"green": (0, 177, 64), "blue": (0, 71, 187)}


@lru_cache(maxsize=16)
def _key_tables(color, strength):
    """For every pair of U and V: how much of the person is kept (0 to 1), and the U and V
    without the screen's light on them. Brightness plays no part, so shadows on the screen
    disappear with it."""
    u, v = np.meshgrid(np.arange(256, dtype=np.float32) - 128, np.arange(256, dtype=np.float32) - 128, indexing="ij")
    direction = (FROM_RGB @ np.array(KEY_COLORS[color], np.float32))[1:]
    direction /= np.linalg.norm(direction)
    along = u * direction[0] + v * direction[1]
    across = np.abs(u * direction[1] - v * direction[0])
    likeness = along - across * 0.8         # how strongly it has the colour of the screen
    full = 62 - strength * 0.5
    low = full * 0.4
    keep = 1 - np.clip((likeness - low) / (full - low), 0, 1)
    spill = np.maximum(likeness, 0)
    clean = [np.clip(np.rint(plane - spill * part + 128), 0, 255).astype(np.uint8)
             for plane, part in ((u, direction[0]), (v, direction[1]))]
    return keep.astype(np.float32).ravel(), clean[0].ravel(), clean[1].ravel()


def replace_screen(front, behind, color, strength):
    """The people of one picture in front of another picture of the same size."""
    width, height = size_of(front)
    keep_table, u_table, v_table = _key_tables(color, strength)
    luma, chroma_u, chroma_v = planes(front)
    pair = (chroma_u.astype(np.uint16) << 8) | chroma_v
    keep = cv2.blur(keep_table[pair], (3, 3))
    result = np.empty_like(front)
    out = planes(result)
    whole = cv2.resize(keep, (width, height), interpolation=cv2.INTER_LINEAR)
    back = planes(behind)
    out[0][:] = cv2.blendLinear(luma, back[0], whole, 1 - whole)
    for index, table in ((1, u_table), (2, v_table)):
        out[index][:] = cv2.blendLinear(table[pair], back[index], keep, 1 - keep)
    return result


TICKER_COLOR = (58, 26, 118)
WAVES = (0.56, 0.18)        # where a sound file's waves are, as shares of the height: top and size


def backdrop(image, width, height):
    """An image as a whole picture, cut to fit without stretching; plain purple without one."""
    if image is None:
        image = Image.new("RGB", (width, height), TICKER_COLOR)
    image = ImageOps.fit(image.convert("RGB"), (width, height), Image.LANCZOS)
    luma, chroma_u, chroma_v = cv2.split(cv2.transform(np.asarray(image, np.float32), FROM_RGB))
    half = lambda plane: cv2.resize(plane, (width // 2, height // 2), interpolation=cv2.INTER_AREA)
    result = blank(width, height)
    for plane, values, middle in zip(planes(result), (luma, half(chroma_u), half(chroma_v)), (16, 128, 128)):
        plane[:] = np.clip(np.rint(values + middle), 0, 255)
    result.setflags(write=False)
    return result


@lru_cache(maxsize=8)
def _slide_text(text, height, width):
    size = even(height * 0.1)
    while size > 12 and font(size).getlength(text) > width:
        size -= 2
    return label(text, size, width)


def slide(background, text):
    """A message in the middle of a background picture."""
    result = background.copy()
    if text:
        width, height = size_of(result)
        sprite = _slide_text(text, height, even(width * 0.85))
        sprite.draw(result, (width - sprite.width) / 2, (height - sprite.height) / 2)
    return result


def with_waves(background, waves):
    """The light sound waves of one picture over another one."""
    result = background.copy()
    width, height = size_of(result)
    top = even(height * WAVES[0])
    band = slice(top, top + even(height * WAVES[1]))
    result[band] = cv2.max(result[band], waves[band])
    return result


@lru_cache(maxsize=16)
def _ticker_strip(text, width, height):
    """The Y, U and V planes of one round: an empty screen, then the text."""
    size = even(height * 0.62)
    length = even(font(size).getlength(text) + size)
    image = Image.new("L", (width + length, height), 0)
    ImageDraw.Draw(image).text((width + size // 2, height // 2), text, fill=255, font=font(size), anchor="lm")
    ink = np.asarray(image, np.float32) / 255
    color = FROM_RGB @ np.array(TICKER_COLOR, np.float32) + (16, 128, 128)
    half = cv2.resize(ink, (ink.shape[1] // 2, height // 2), interpolation=cv2.INTER_AREA)
    return [(color[index] + (light - color[index]) * layer).astype(np.uint8)
            for index, (layer, light) in enumerate(((ink, 235), (half, 128), (half, 128)))]


def ticker_height(height):
    return even(height * 0.07)


def draw_ticker(picture, text, moved):
    """Text running along the bottom, in its reading direction. moved: pixels since it started."""
    width, height = size_of(picture)
    bar = ticker_height(height)
    strip = _ticker_strip(text, width, bar)
    total = strip[0].shape[1]
    start = even(moved % total)
    if starts_rtl(text):
        start = (total - start) % total
    for index, (plane, layer) in enumerate(zip(planes(picture), strip)):
        shift = 1 if index else 0
        first = layer[:, start >> shift:(start + width) >> shift]
        plane[-layer.shape[0]:, :first.shape[1]] = first
        if first.shape[1] < plane.shape[1]:
            plane[-layer.shape[0]:, first.shape[1]:] = layer[:, :plane.shape[1] - first.shape[1]]


@lru_cache(maxsize=64)
def no_signal(name, width, height):
    picture = blank(width, height, 40)
    size = max(12, height // 16)
    sprite = Sprite([(shorten(name, size, width * 0.8), size), ("NO SIGNAL", size)])
    sprite.draw(picture, (width - sprite.width) / 2, (height - sprite.height) / 2)
    picture.setflags(write=False)
    return picture
