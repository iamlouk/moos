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
