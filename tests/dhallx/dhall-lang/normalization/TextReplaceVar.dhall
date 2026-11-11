-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/TextReplaceVarA.dhall | FileCheck %s

-- CHECK: {{\\x : Text -> "\$[{]x[}]\$[{]x[}]\$[{]x[}]"}}
