-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/IntegerClampA.dhall | FileCheck %s

-- CHECK: {{Integer/clamp}}
