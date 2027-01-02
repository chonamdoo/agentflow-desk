const ProjectImprovement = NaraFlows.register({
  screen:"projectProposals",param:"improveCase",initial:"reviewList",group:"작업",name:"제안과 배운 것",
  description:"프로젝트 설정에서 제안을 검토하고 배운 것을 남겨요. 초안 복사나 검토 저장은 파일을 바꾸지 않아요.",
  cases:Object.fromEntries(Object.entries(ProjectReview.examples).map(([key,label])=>[key,{label,step:637}])),
  View:ProjectReview.Review,
});
