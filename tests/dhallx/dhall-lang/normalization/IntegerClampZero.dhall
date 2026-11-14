-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/IntegerClampZeroA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{0}}
