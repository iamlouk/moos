-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/IntegerPositiveA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\+1}}
