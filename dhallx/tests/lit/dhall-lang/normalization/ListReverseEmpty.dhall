-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/ListReverseEmptyA.dhall | FileCheck %s

-- CHECK: {{\\T : Type -> \[\] : List T}}
