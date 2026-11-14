-- RUN: %dhall --parse %lang/tests/parser/success/unit/import/environmentVariablePosixA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{env:"\\[[:cntrl:]][[:cntrl:]][[:cntrl:]]}}
-- CHECK-NEXT: {{[[:cntrl:]]	[[:cntrl:]]!<\[~}}
