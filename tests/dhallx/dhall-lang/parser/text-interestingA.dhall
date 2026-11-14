-- RUN: %dhall --parse %lang/tests/parser/success/text/interestingA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\\x : Text -> "\$[{]x[}]    baz}}
-- CHECK-NEXT: {{    bar}}
-- CHECK-NEXT: {{  foo}}
-- CHECK-NEXT: {{"}}
