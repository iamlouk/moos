-- RUN: %dhall --parse %lang/tests/parser/success/text/escapedSingleQuotedStringA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{"\$[{]}}
-- CHECK-NEXT: {{''}}
-- CHECK-NEXT: {{"}}
