-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/ListHeadEmptyA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\\T : Type -> None T}}
