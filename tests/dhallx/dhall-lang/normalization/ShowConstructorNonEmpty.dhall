-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/ShowConstructorNonEmptyA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{"A"}}
