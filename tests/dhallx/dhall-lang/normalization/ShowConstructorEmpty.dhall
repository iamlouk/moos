-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/ShowConstructorEmptyA.dhall | FileCheck %s

-- CHECK: {{"A"}}
