-- RUN: %dhall --parse %lang/tests/parser/success/unit/RecordLitEmptyLeadingCommaA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{[{]=[}]}}
