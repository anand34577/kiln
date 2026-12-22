# Executed on the board by mpremote. Kiln supplies files, token and preparing.
# Paths come only from the host snapshot. Never interpret a device-side journal.
import os
import hashlib
import binascii

base = ".kiln-transfer/"
owner = base + token
pending = base + "pending"
done = base + "done"


def exists(path):
    try:
        os.stat(path)
        return True
    except OSError as error:
        if error.args[0] != 2:
            raise
        return False


def remove(path):
    if exists(path):
        os.remove(path)


def verify(path, expected):
    digest = hashlib.sha256()
    with open(path, "rb") as stream:
        while True:
            block = stream.read(512)
            if not block:
                break
            digest.update(block)
    if binascii.hexlify(digest.digest()).decode() != expected:
        raise ValueError("Verification failed for " + path)


def rollback():
    # Move new files back to staging first. Repeating this after a second
    # interruption is safe even if the original has already been restored.
    for i in range(len(files) - 1, -1, -1):
        path, expected = files[i]
        new = base + str(i)
        old = new + ".bak"
        if not exists(new) and exists(path):
            verify(path, expected)
            os.rename(path, new)
        if exists(old):
            os.rename(old, path)
    remove(pending)


def cleanup():
    for i in range(len(files)):
        remove(base + str(i) + ".bak")
    remove(done)
    os.rmdir(owner)
    os.rmdir(".kiln-transfer")


def transfer():
    if preparing:
        if exists(".kiln-transfer"):
            if not exists(owner):
                raise ValueError("Inspect .kiln-transfer first or retry the original plan")
            if exists(pending):
                rollback()
            if exists(done):
                cleanup()
        if not exists(".kiln-transfer"):
            os.mkdir(".kiln-transfer")
            os.mkdir(owner)
        for path, expected in files:
            parent = ""
            for part in path.split("/")[:-1]:
                parent += part
                if not exists(parent):
                    os.mkdir(parent)
                parent += "/"
            if exists(path) and os.stat(path)[0] & 0x4000:
                raise ValueError("Directory at " + path)
        return
    if not exists(owner) or exists(pending) or exists(done):
        raise ValueError("Unexpected transfer state")
    for i, item in enumerate(files):
        verify(base + str(i), item[1])
    with open(pending, "wb"):
        pass
    try:
        for i, item in enumerate(files):
            path, expected = item
            new = base + str(i)
            if exists(path):
                os.rename(path, new + ".bak")
            os.rename(new, path)
            verify(path, expected)
        os.rename(pending, done)
    except Exception:
        rollback()
        raise
    cleanup()
    print("Kiln verified " + token)


transfer()
