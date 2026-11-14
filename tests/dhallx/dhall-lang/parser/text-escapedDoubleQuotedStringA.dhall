-- RUN: %dhall --parse %lang/tests/parser/success/text/escapedDoubleQuotedStringA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{"\\"\$\\/[[:cntrl:]][[:cntrl:]]}}
-- CHECK-NEXT: {{[[:cntrl:]]	𝄞 ∀\(a : Type\) → a"}}
