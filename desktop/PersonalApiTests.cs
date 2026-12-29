#if TEST_UI
using System;
using System.Collections.Generic;
using System.Linq;
using System.Net;
using System.Net.Http;
using System.Text;
using System.Threading;
using System.Threading.Tasks;
using J = System.Collections.Generic.Dictionary<string,object>;

namespace GptApi {
partial class Shell {
    static void TestPersonalApi() {
        Task.Run(() => PersonalConnection.OfflineChecks()).GetAwaiter().GetResult();
    }
    sealed partial class PersonalConnection {
        sealed class FakePersonalHandler : HttpMessageHandler {
            public string Content,Sent,Endpoint;
            public HttpStatusCode Status=HttpStatusCode.OK;
            public int Calls;
            public bool HeadersValid=true;
            protected override async Task<HttpResponseMessage> SendAsync(HttpRequestMessage request,CancellationToken ct) {
                Calls++;
                HeadersValid &= request.RequestUri.Scheme=="https" && request.RequestUri.Host=="api.openai.com"
                    && request.RequestUri.IsDefaultPort && request.Headers.Authorization.Scheme=="Bearer"
                    && request.Headers.Authorization.Parameter==TestKey && !request.Headers.Contains("X-CSRF-Token")
                    && !request.Headers.Contains("Cookie") && !request.Headers.Contains("Origin");
                Endpoint=request.RequestUri.PathAndQuery;
                Sent=request.Content==null?"":await request.Content.ReadAsStringAsync();
                string type=Endpoint=="/v1/responses" && Status==HttpStatusCode.OK?"text/event-stream":"application/json";
                return new HttpResponseMessage(Status){Content=new StringContent(Content,Encoding.UTF8,type)};
            }
        }
        static readonly string TestKey="sk-proj-"+new string('x',50);
        static void Check(bool pass,string name) {
            if (!pass) throw new Exception("Personal mode test failed: "+name);
        }
        static async Task MustFail(Func<Task<J>> run) {
            bool denied=false;
            try { await run(); }
            catch(PersonalError ex) { denied=!ex.ToString().Contains(TestKey); }
            Check(denied,"expected safe rejection");
        }
        internal static async Task OfflineChecks() {
            var ct=CancellationToken.None;
            var mock=new FakePersonalHandler();
            using (var user=new PersonalConnection(TestKey,mock)) {
                mock.Content=Json(new { data=new[]{new{id="gpt-5.4-mini"},new{id="gpt-image-2.6-flare"},new{id="unknown"}} });
                var result=await user.Connect(ct);
                Check(mock.Endpoint=="/v1/models" && mock.Sent=="" && mock.Calls==1,"list without generation");
                var u=Obj(result,"user");
                Check(S(u,"role")=="personal" && !B(result,"key_management") && Arr(u,"operations").Length==0 &&
                    Arr(result,"models").Length==2 && !Json(result).Contains(TestKey),"account isolation");
                using(var other=new PersonalConnection(TestKey+"2",new FakePersonalHandler()))
                    Check(other.Profile!=user.Profile,"separate histories");
                var attachments=new[] {
                    new {name="private.md",mime="text/markdown",data=Convert.ToBase64String(Utf8.GetBytes("附件内容"))},
                    new {name="private.png",mime="image/png",data="AQID"},
                    new {name="private.pdf",mime="application/pdf",data="VGhpcyBpcyBhIHRlc3Q="}
                };
                var chat=new {model="gpt-5.4-mini",source="team",request_id="local-id",search=true,
                    reasoning_effort="high",instructions="测试",messages=new[]{new{role="user",content="测试问题"}},attachments};
                var response=new {type="response.completed",response=new {status="completed",
                    usage=new{input_tokens=11,output_tokens=7},
                    output=new[]{new {type="message",content=new[]{new {type="output_text",text="结果",
                        annotations=new[]{new {type="url_citation",url="https://example.org/x",title="来源"},
                            new {type="url_citation",url="file:///bad",title="不可用"}}}}}}}};
                var first="data: "+Json(new {type="response.output_text.delta",delta="结果"})+"\n\n";
                mock.Content=first+"data: "+Json(response)+"\n\n";
                var buffer=new StringBuilder();
                var reply=await user.Complete(chat,v=>buffer.Append(v),ct);
                Check(mock.Endpoint=="/v1/responses" && buffer.ToString()=="结果" && Arr(reply,"sources").Length==1,"stream and citations");
                var payload=Parse(mock.Sent);
                Check(payload.ContainsKey("store") && !B(payload,"store") && B(payload,"stream") && S(Obj(payload,"reasoning"),"effort")=="high" &&
                    !payload.ContainsKey("request_id") && !payload.ContainsKey("source") && !mock.Sent.Contains(TestKey) && !mock.Sent.Contains("private."),"payload");
                Check(mock.Sent.Contains("input_image") && mock.Sent.Contains("input_file") && mock.Sent.Contains("附件内容") &&
                    mock.Sent.Contains("web_search"),"tools and attachments");
                mock.Content=first;
                await MustFail(()=>user.Complete(chat,v=>{},ct));
                Check(mock.Calls==3 && user.completed==1 && user.submitted==2,"no retries on disconnect");
                mock.Content=Json(new {data=new[]{new {b64_json="iVBORw0KGgo="}},usage=new{input_tokens=1,output_tokens=2}});
                var image=await user.Complete(new {model="gpt-image-2.6-flare",prompt="示意图",size="1024x1024",quality="low"},null,ct);
                Check(S(image,"mime")=="image/png" && mock.Endpoint=="/v1/images/generations" &&
                    user.imageCount==1 && user.inputs==12 && user.outputs==9,"image and tokens");
                mock.Content="data: "+Json(new {type="response.incomplete",response=new {
                    incomplete_details=new{reason="max_output_tokens"},usage=new{input_tokens=3,output_tokens=6}}})+"\n\n";
                await MustFail(()=>user.Complete(chat,v=>{},ct));
                Check(user.incomplete==1 && user.inputs==15 && user.outputs==15 && user.UsageText().Contains("待核对 1 次"),"usage on incomplete stream");
                mock.Content="data: "+Json(response)+"\n\n";
                buffer.Clear();
                await user.Complete(chat,v=>buffer.Append(v),ct);
                Check(buffer.ToString()=="结果","fallback for complete response with no deltas");
                mock.Status=HttpStatusCode.Unauthorized;
                mock.Content=Json(new {error=new {message=TestKey}});
                await MustFail(()=>user.Complete(chat,v=>{},ct));
                Check(user.refused==1 && mock.HeadersValid,"request isolation");
                int before=mock.Calls;
                try {await user.Complete(chat,v=>{},new CancellationToken(true));throw new Exception("Expected cancellation");}
                catch(OperationCanceledException){}
                await MustFail(()=>user.Complete(new {model="gpt-image-2.6-flare",prompt=TestKey},null,ct));
                Check(mock.Calls==before,"cancel and reject own key before sending");
            }
            mock=new FakePersonalHandler {Content=Json(new{data=new[]{new{id="gpt-4.1-mini"},new{id="gpt-image-1.5"},new{id="unknown"}}})};
            using(var limited=new PersonalConnection(TestKey,mock)){
                var result=await limited.Connect(ct);
                Check(Strings(Obj(result,"user"),"models").SequenceEqual(new[]{"gpt-4.1-mini","gpt-image-1.5"}),"use only listed direct models");
            }
            mock=new FakePersonalHandler {Status=HttpStatusCode.Forbidden,Content=Json(new {error=new {message="Missing scopes: api.model.read"}})};
            using(var restricted=new PersonalConnection(TestKey,mock)) {
                var result=await restricted.Connect(ct);
                Check(B(result,"model_list_restricted") && mock.Calls==1,"limited list permissions");
            }
            foreach(var code in new[]{HttpStatusCode.Unauthorized,HttpStatusCode.Forbidden,HttpStatusCode.Redirect}) {
                mock=new FakePersonalHandler {Status=code,Content=Json(new{error=new {message=TestKey}})};
                using(var rejected=new PersonalConnection(TestKey,mock))
                    await MustFail(()=>rejected.Connect(ct));
            }
            bool blocked=false;
            try { using(var admin=new PersonalConnection("sk-admin-"+new string('a',40),new FakePersonalHandler())){} }
            catch(PersonalError) { blocked=true; }
            Check(blocked,"reject organizational credentials");
        }
    }
}
}
#endif
