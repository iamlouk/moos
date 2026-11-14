-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/TextReplaceAbstractA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\\x : Text -> "_-\$[{]x[}]-__-\$[{]x[}]-_"}}
