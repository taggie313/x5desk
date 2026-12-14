"""Compare three matching READ_PARAMS replies offline without disclosing values."""
import argparse
from collections import defaultdict
import json
from pathlib import Path


def varint(data, pos):
    value = 0
    for shift in range(0, 70, 7):
        if pos >= len(data):
            raise ValueError("truncated varint")
        byte = data[pos]
        pos += 1
        if shift == 63 and byte > 1:
            raise ValueError("oversize varint")
        value |= (byte & 127) << shift
        if byte < 128:
            return value, pos
    raise ValueError("oversize varint")


def fields(data):
    pos = 0
    while pos < len(data):
        tag, pos = varint(data, pos)
        number, wire = divmod(tag, 8)
        if not 1 <= number < (1 << 29):
            raise ValueError("invalid field number")
        if wire == 0:
            value, pos = varint(data, pos)
        else:
            if wire == 2:
                size, pos = varint(data, pos)
            elif wire in (1, 5):
                size = 8 if wire == 1 else 4
            else:
                raise ValueError("unsupported wire type")
            if size > len(data) - pos:
                raise ValueError("truncated field")
            value = data[pos:pos + size]
            pos += size
        yield number, wire, value


def reply(data):
    keys, payload = [], None
    for number, wire, value in fields(data):
        if number == 1 and wire == 0:
            keys.append(value)
        elif number == 1 and wire == 2:
            pos = 0
            while pos < len(value):
                key, pos = varint(value, pos)
                keys.append(key)
        elif (number, wire) == (2, 2) and payload is None:
            payload = value
        else:
            raise ValueError("unexpected READ_PARAMS envelope")
    if not keys or payload is None:
        raise ValueError("need a key list and parameters")
    values = defaultdict(list)
    for number, wire, value in fields(payload):
        values[number].append((wire, value))
    return sorted(keys), values


def compare(before, during, after):
    (a, x), (b, y), (c, z) = map(reply, (before, during, after))
    if a != b or b != c:
        raise ValueError("different key lists, repeat with identical queries")
    result = dict(returned=[], persisted=[], drifted=[], unstable=[], unchanged=0)
    observed = sorted(x.keys() | y.keys() | z.keys())
    for n in observed:
        first, middle, last = x.get(n), y.get(n), z.get(n)
        if first == middle == last:
            result["unchanged"] += 1
        elif first == last:
            result["returned"].append(n)
        elif first == middle:
            result["drifted"].append(n)
        elif middle == last:
            result["persisted"].append(n)
        else:
            result["unstable"].append(n)
    result["echo_only"] = sorted(set(a).difference(observed))
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("before", "during", "after"):
        parser.add_argument(name, type=Path)
    args = parser.parse_args()
    try:
        data = []
        for path in (args.before, args.during, args.after):
            with path.open("rb") as source:
                block = source.read(65537)
            if len(block) > 65536:
                raise ValueError("reply exceeds 64 KiB")
            data.append(block)
        print(json.dumps(compare(*data), sort_keys=True))
    except (OSError, ValueError) as error:
        parser.error(str(error))


if __name__ == "__main__":
    main()
