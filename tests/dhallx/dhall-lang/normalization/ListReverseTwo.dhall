-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/ListReverseTwoA.dhall | FileCheck %s

-- CHECK: {{\[2, 1\]}}
