# Trusted PlatformIO pre-script for the pinned ESP32-C3 default layout.
# The framework normally supplies these images only during BuildProgram.
Import("env")
import hashlib
import os

framework = env.PioPlatform().get_package_dir("framework-arduinoespressif32")
ota = os.path.join(framework, "tools", "partitions", "boot_app0.bin")
with open(ota, "rb") as image:
    if hashlib.sha256(image.read()).hexdigest() != "f94c5d786a7a8fab06ac5d10e33bf37711a6697636dc037559ea19cc410a17f0":
        raise ValueError("Unexpected ESP32 OTA initialization image")
env.Replace(FLASH_EXTRA_IMAGES=[
    ("0x0000", "$BUILD_DIR/bootloader.bin"),
    ("0x8000", "$BUILD_DIR/partitions.bin"),
    ("0xe000", ota),
])
