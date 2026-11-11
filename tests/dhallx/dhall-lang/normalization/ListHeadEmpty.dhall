-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/ListHeadEmptyA.dhall | FileCheck %s

-- CHECK: {{\\T : Type -> None T}}
