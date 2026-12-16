// Encode the same observed check for structured replies, text turns and reviews.
export function passedResult(id, evidence, message = evidence) {
  return { message, status: 'done', verdict: 'PASS', checks: [{ id, status: 'passed', evidence, command: '' }] };
}

export function passedReport(id, evidence, tag = 'VERIFY_VERDICT') {
  const { checks } = passedResult(id, evidence);
  return `${evidence}\nVERIFY_CHECKS ${JSON.stringify(checks)}\n${tag} PASS`;
}

export function passedVerification(id, evidence) {
  return passedReport(id, evidence) + '\nHABLYU_RESULT done';
}

export function passedReview(id, evidence) {
  return passedReport(id, evidence, 'REVIEW_VERDICT');
}

export function failedReport(id, evidence, tag = 'VERIFY_VERDICT') {
  const checks = [{ id, status: 'failed', evidence, command: '' }];
  return `${evidence}\nVERIFY_CHECKS ${JSON.stringify(checks)}\n${tag} FIX`;
}
