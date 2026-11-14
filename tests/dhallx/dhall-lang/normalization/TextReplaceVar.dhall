-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/TextReplaceVarA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\\x : Text -> "\$[{]x[}]\$[{]x[}]\$[{]x[}]"}}
