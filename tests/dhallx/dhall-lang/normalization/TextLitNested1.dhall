-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/TextLitNested1A.dhall | FileCheck %s

-- CHECK: {{\\x : Text -> x}}
