-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/ListLastEmptyA.dhall | FileCheck %s

-- CHECK: {{\\T : Type -> None T}}
