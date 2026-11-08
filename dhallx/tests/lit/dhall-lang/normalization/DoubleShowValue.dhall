-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/DoubleShowValueA.dhall | FileCheck %s

-- CHECK: {{"1\.2"}}
