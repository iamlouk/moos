-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/ListReverseEmptyA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\\T : Type -> \[\] : List T}}
