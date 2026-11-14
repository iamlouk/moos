-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/TimeAsRecordA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{2000-01-01T12:00:00\+08:00}}
