-- RUN: %dhall --parse %lang/tests/parser/success/leadingTabsA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{"}}
-- CHECK-NEXT: {{"}}
