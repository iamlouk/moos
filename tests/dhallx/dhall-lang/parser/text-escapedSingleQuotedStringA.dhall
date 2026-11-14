-- RUN: %dhall --parse %lang/tests/parser/success/text/escapedSingleQuotedStringA.dhall | FileCheck %s

-- CHECK: {{"\$[{]}}
-- CHECK-NEXT: {{''}}
-- CHECK-NEXT: {{"}}
