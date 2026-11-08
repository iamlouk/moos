-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/BareInterpolationA.dhall | FileCheck %s

-- CHECK: {{\\x : Text -> x}}
