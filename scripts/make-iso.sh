#!/bin/sh
# Builds a hybrid BIOS/UEFI ISO:
#   make-iso.sh <kernel> <programs> <output.iso> [cmdline] [resolution]
# Every file in the directory <programs> becomes a program that CLOS can run.
set -eu

kernel=$1
programs=$2
output=$3
cmdline=${4:-}
resolution=${5:-1280x800}

# A fixed date makes equal inputs produce identical images.
: "${SOURCE_DATE_EPOCH:=1797984000}"
export SOURCE_DATE_EPOCH

cd "$(dirname "$0")/.."
limine=build/limine
root=$(mktemp -d)
trap 'rm -rf "$root"' EXIT

for binary in "$kernel" "$programs"/*; do
    if grep -q -a -F "$HOME/" "$binary"; then
        echo "$binary contains paths below $HOME. Build it with make." >&2
        exit 1
    fi
done

mkdir -p "$root/boot/limine" "$root/boot/programs" "$root/EFI/BOOT" "$root/licenses"
cp "$kernel" "$root/boot/clos-kernel"
sed "s|@CMDLINE@|$cmdline|; s|@RESOLUTION@|$resolution|" boot/limine.conf > "$root/boot/limine/limine.conf"
for program in "$programs"/*; do
    name=$(basename "$program")
    cp "$program" "$root/boot/programs/$name"
    echo "    module_path: boot():/boot/programs/$name" >> "$root/boot/limine/limine.conf"
done
cp "$limine/limine-bios.sys" "$limine/limine-bios-cd.bin" "$limine/limine-uefi-cd.bin" \
    "$root/boot/limine/"
cp "$limine/BOOTX64.EFI" "$root/EFI/BOOT/"

# The licenses of everything the ISO redistributes in binary form.
cp LICENSE "$root/licenses/CLOS.txt"
cp THIRD_PARTY.md "$root/licenses/"
cp "$limine/LICENSE" "$root/licenses/Limine.txt"
cp "$limine/3RDPARTY.md" "$root/licenses/Limine-third-party.md"
cp crates/clos-ui/assets/OFL-*.txt "$root/licenses/"
if [ -f build/licenses.txt ]; then
    cp build/licenses.txt "$root/licenses/libraries.txt"
fi

# File modes depend on where the project is stored, for example under WSL.
chmod -R u=rwX,go=rX "$root"
find "$root" -type f -exec chmod 644 {} +
find "$root" -exec touch --no-dereference --date="@$SOURCE_DATE_EPOCH" {} +

mkdir -p "$(dirname "$output")"
rm -f "$output"
log="$root.log"
trap 'rm -rf "$root" "$log"' EXIT
xorriso -as mkisofs -quiet -R -r -J -V CLOS \
    -b boot/limine/limine-bios-cd.bin \
    -no-emul-boot -boot-load-size 4 -boot-info-table -hfsplus \
    -apm-block-size 2048 --efi-boot boot/limine/limine-uefi-cd.bin \
    -efi-boot-part --efi-boot-image --protective-msdos-label \
    "$root" -o "$output" > "$log" 2>&1 || { cat "$log" >&2; exit 1; }
"$limine/limine" bios-install "$output" > "$log" 2>&1 || { cat "$log" >&2; exit 1; }
echo "Created $output"
