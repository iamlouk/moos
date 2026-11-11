-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/MergeEmptyAlternativeA.dhall | FileCheck %s

-- CHECK: {{\\x : Bool -> x}}
