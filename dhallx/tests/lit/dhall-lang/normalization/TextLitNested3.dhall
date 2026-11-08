-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/TextLitNested3A.dhall | FileCheck %s

-- CHECK: {{\\x : Text -> x}}
