-- RUN: %dhall --parse %lang/tests/parser/success/text/multilineTabsA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{"hai}}
-- CHECK-NEXT: {{	there}}
-- CHECK-NEXT: {{   lol}}
-- CHECK-NEXT: {{"}}
