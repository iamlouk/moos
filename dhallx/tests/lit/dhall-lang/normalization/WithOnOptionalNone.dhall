-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/WithOnOptionalNoneA.dhall | FileCheck %s

-- CHECK: {{None Natural}}
