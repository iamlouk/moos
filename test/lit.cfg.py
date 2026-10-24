import os

import lit.formats

config.name = "moos"
config.test_format = lit.formats.ShTest()
config.suffixes = [".test"]
config.test_source_root = os.path.dirname(os.path.abspath(__file__))
config.test_exec_root = config.test_source_root
config.maxIndividualTestTime = 60

moos_root = os.path.dirname(config.test_source_root)
llvm_bin = os.path.join(
    os.path.dirname(moos_root), "llvm-project", "build", "rel+deb", "bin"
)

config.substitutions.append(("%{qemu}", os.path.join(config.test_source_root, "run.sh")))
config.substitutions.append(("%{FileCheck}", os.path.join(llvm_bin, "FileCheck")))
config.substitutions.append(("%{dtb}", os.path.join(moos_root, "build", "moos.dtb")))
# virtio-mmio 9p: modern only (force-legacy=off), fsdev backend + device
config.substitutions.append(
    (
        "%{virtfs}",
        "-global virtio-mmio.force-legacy=off "
        "-fsdev local,id=fsdev0,path="
        + os.path.join(config.test_source_root, "fixture")
        + ",security_model=none "
        "-device virtio-9p-device,fsdev=fsdev0,mount_tag=share",
    )
)
