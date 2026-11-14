-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/DoubleShowValueA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{"1\.2"}}
