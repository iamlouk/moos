-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/ListLengthEmptyA.dhall | FileCheck %s

-- CHECK: {{\\T : Type -> 0}}
