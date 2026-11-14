-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/IntegerClampPositiveA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{5}}
