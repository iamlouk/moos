-- XFAIL: *
-- RUN: %dhall --parse %lang/tests/parser/success/text/escapedDoubleQuotedStringA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{.*}}
