-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/NoneA.dhall | FileCheck %s

-- CHECK: {{None}}
