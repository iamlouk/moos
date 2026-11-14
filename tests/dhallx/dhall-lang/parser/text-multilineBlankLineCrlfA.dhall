-- XFAIL: *
-- RUN: %dhall --parse %lang/tests/parser/success/text/multilineBlankLineCrlfA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{"    hello}}
-- CHECK-NEXT: {{}}
-- CHECK-NEXT: {{    there}}
-- CHECK-NEXT: {{"}}
