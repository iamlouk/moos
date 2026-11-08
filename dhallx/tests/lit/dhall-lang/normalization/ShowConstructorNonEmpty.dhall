-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/ShowConstructorNonEmptyA.dhall | FileCheck %s

-- CHECK: {{"A"}}
