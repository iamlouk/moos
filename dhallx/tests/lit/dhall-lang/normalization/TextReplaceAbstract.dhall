-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/TextReplaceAbstractA.dhall | FileCheck %s

-- CHECK: {{\\x : Text -> "_-\$[{]x[}]-__-\$[{]x[}]-_"}}
