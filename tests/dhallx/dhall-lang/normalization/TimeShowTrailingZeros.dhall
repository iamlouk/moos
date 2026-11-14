-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/TimeShowTrailingZerosA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{"12:00:00\.100"}}
