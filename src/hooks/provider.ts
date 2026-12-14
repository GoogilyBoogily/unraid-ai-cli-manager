export default function (pi) {
  const id = process.env.AIM_MODEL
  pi.registerProvider("aim", {
    baseUrl: process.env.AIM_ENDPOINT,
    api: process.env.AIM_API,
    apiKey: "$AIM_PROVIDER_KEY",
    models: [{
      id, name: id, reasoning: false, input: ["text"],
      cost: {input: 0, output: 0, cacheRead: 0, cacheWrite: 0},
      contextWindow: 32768, maxTokens: 4096
    }]
  })
}
