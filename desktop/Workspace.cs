using System;
using System.Collections.Generic;
using System.IO;
using System.Linq;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Media;
using System.Windows.Media.Imaging;
using System.Threading;
using System.Threading.Tasks;
using Microsoft.Win32;
using J=System.Collections.Generic.Dictionary<string,object>;
namespace GptApi {
partial class Shell : Window {
    string draft="";
    TextBox filter,composer;
    StackPanel threads,timeline;
    ScrollViewer scroll;
    readonly List<string> attached=new List<string>();
    string imageChoice="";
    string imageSize="1024x1024",quality="medium";
    CancellationTokenSource working;
    bool railHidden,showProjects=true,showRecent=true,searchOpen;
    string searchText="";
    Border versionDot;
    TextBlock scheduleLabel;
    Button Nav(string label,Action act){
        var b=Quiet(label,act);b.HorizontalContentAlignment=HorizontalAlignment.Left;
        b.Margin=new Thickness(0,1,0,1);b.Padding=new Thickness(10,5,10,5);return b;
    }
    void NewThread(){
        if(working!=null)return;
        ResetWorkspace();activeChat=null;mode="ask";draft="";attached.Clear();
        BuildWorkspace();composer.Focus();
    }
    void OpenChat(Chat chat){
        if(working!=null||activeChat==chat)return;
        ResetWorkspace();draft="";attached.Clear();activeChat=chat;project=chat.Project??"";mode="ask";
        SaveHistory();BuildWorkspace();composer.Focus();
    }
    void ListChats(){
        threads.Children.Clear();string q=searchText.Trim();
        var matches=history.Chats.Where(x=>(project==""||x.Project==project||q.Length>0)&&(q==""||
            x.Title.IndexOf(q,StringComparison.OrdinalIgnoreCase)>=0||x.Items.Any(l=>(l.Text??"").IndexOf(q,StringComparison.OrdinalIgnoreCase)>=0)));
        foreach(var c in matches.OrderByDescending(x=>x.Pinned)){
            var row=new DockPanel{LastChildFill=true};
            var more=Tiny("more","聊天设置",()=>Manage(c));more.Opacity=.52;
            DockIt(row,more,Dock.Right);var label=(c.Pinned?"★  ":"")+c.Title;
            var button=Nav(label,()=>OpenChat(c));button.HorizontalContentAlignment=HorizontalAlignment.Stretch;
            button.Content=Caption(label);button.ToolTip=c.Title;
            if(c==activeChat)button.Background=soft;row.Children.Add(button);threads.Children.Add(row);
        }
        if(threads.Children.Count==0&&q.Length>0)threads.Children.Add(Note("没有匹配的聊天"));
    }
    void SearchChats(){
        if(working!=null)return;
        bool wasOpen=searchOpen&&filter!=null&&filter.IsKeyboardFocusWithin;
        if(wasOpen){searchOpen=false;searchText="";BuildWorkspace();composer.Focus();return;}
        searchOpen=true;railHidden=false;showRecent=true;BuildWorkspace();filter.Focus();filter.SelectAll();
    }
    void JumpProject(string target){
        if(working!=null)return;
        project=target;searchText="";searchOpen=false;showRecent=true;NewThread();
    }
    void BuildRail(Grid grid){
        grid.ColumnDefinitions.Add(new ColumnDefinition{Width=new GridLength(railHidden?0:238)});
        grid.ColumnDefinitions.Add(new ColumnDefinition());
        var side=new DockPanel{Margin=new Thickness(11,11,11,10),IsEnabled=working==null};
        var left=new Border{Background=rail,Child=side,Visibility=railHidden?Visibility.Collapsed:Visibility.Visible};grid.Children.Add(left);
        var top=new StackPanel();DockIt(side,top,Dock.Top);
        var brand=new DockPanel{Margin=new Thickness(5,0,0,13)};
        DockIt(brand,Tiny("rail","收起侧栏  Ctrl+B",()=>{railHidden=true;BuildWorkspace();}),Dock.Right);
        var title=Caption("GPT-API",16,ink,true);title.Margin=new Thickness(7,0,0,0);
        brand.Children.Add(Row(Miku("icon",32),title));top.Children.Add(brand);
        var start=ItemButton("new","新聊天",NewThread);start.ToolTip="Ctrl + N";
        if(activeChat==null)start.Background=soft;
        top.Children.Add(start);top.Children.Add(ItemButton("plugin","插件",Agents));
        var schedule=ItemButton("clock","定时任务",ShowSchedules);
        scheduleLabel=(TextBlock)((DockPanel)schedule.Content).Children[1];SetScheduleBadge(scheduleCount);top.Children.Add(schedule);

        var footer=new StackPanel();DockIt(side,footer,Dock.Bottom);
        var user=new DockPanel{Margin=new Thickness(1,0,1,0)};
        var name=PersonalMode?"个人 Key":S(UserData,"username");if(name=="")name="用户";
        var username=Caption(name,13.5,ink,true);username.Margin=new Thickness(9,0,4,0);
        var initial=Caption(System.Globalization.StringInfo.GetNextTextElement(name).ToUpperInvariant(),12,Brushes.White,true);initial.HorizontalAlignment=HorizontalAlignment.Center;
        var avatar=new Border{Background=accent,Width=28,Height=28,CornerRadius=new CornerRadius(14),Child=initial};
        DockIt(user,avatar,Dock.Left);var gear=new Grid{Width=23,Height=23};gear.Children.Add(Symbol("gear",19,muted));
        versionDot=new Border{Background=accent,CornerRadius=new CornerRadius(5),Height=8,Width=8,VerticalAlignment=VerticalAlignment.Top,HorizontalAlignment=HorizontalAlignment.Right,Visibility=updateVersion==""?Visibility.Collapsed:Visibility.Visible};gear.Children.Add(versionDot);
        DockIt(user,gear,Dock.Right);user.Children.Add(username);
        Button account=null;account=Quiet("账号和设置",()=>AccountMenu(account),user);
        account.HorizontalContentAlignment=HorizontalAlignment.Stretch;account.ToolTip=updateVersion==""?"账号和设置":"发现新版本 "+updateVersion;
        footer.Children.Add(account);updateButton=null;
        var catalog=new StackPanel{Margin=new Thickness(0,20,0,5)};
        Func<string,bool,Action,Button> heading=(nameText,opened,click)=>{
            var arrow=Symbol(opened?"down":"right",12,muted);arrow.Margin=new Thickness(6,1,0,0);
            var b=Quiet(nameText,click,Row(Caption(nameText,12.5,muted,true),arrow));b.HorizontalContentAlignment=HorizontalAlignment.Left;return b;
        };
        var projects=new DockPanel();DockIt(projects,Tiny("plus","管理项目分组",Projects,15),Dock.Right);
        projects.Children.Add(heading("项目",showProjects,()=>{showProjects=!showProjects;BuildWorkspace();}));catalog.Children.Add(projects);
        if(showProjects&&history.Projects.Count>0){
            foreach(string entry in history.Projects){
                var b=ItemButton("folder",entry,()=>JumpProject(project==entry?"":entry));
                if(project==entry)b.Background=soft;b.ToolTip=entry;catalog.Children.Add(b);
            }
        }
        var recent=new DockPanel{Margin=new Thickness(0,9,0,2)};
        DockIt(recent,Tiny("search","搜索聊天  Ctrl+K",SearchChats,16),Dock.Right);
        recent.Children.Add(heading("最近",showRecent,()=>{showRecent=!showRecent;BuildWorkspace();}));catalog.Children.Add(recent);
        filter=Box(searchText);filter.Padding=new Thickness(7,4,7,4);filter.ToolTip="查找标题和内容";
        filter.PreviewKeyDown+=(s,e)=>{if(e.Key==Key.Escape){e.Handled=true;searchOpen=false;searchText="";BuildWorkspace();composer.Focus();}};
        filter.TextChanged+=(s,e)=>{searchText=((TextBox)s).Text;ListChats();};
        threads=new StackPanel();
        if(showRecent){if(searchOpen)catalog.Children.Add(filter);catalog.Children.Add(threads);ListChats();}
        side.Children.Add(new ScrollViewer{Content=catalog,VerticalScrollBarVisibility=ScrollBarVisibility.Auto,HorizontalScrollBarVisibility=ScrollBarVisibility.Disabled});
    }
    void Manage(Chat c){
        if(working!=null)return;
        var w=PanelWindow("对话设置",470,338);var p=new StackPanel{Margin=new Thickness(20)};
        var title=Box(c.Title);var ids=new[]{""}.Concat(history.Projects).ToArray();string target=c.Project??"";
        p.Children.Add(Txt("标题",15,true));p.Children.Add(title);p.Children.Add(Txt("项目"));
        p.Children.Add(Choice(ids.Select(t=>t==""?"未分组":t).ToArray(),Math.Max(0,Array.IndexOf(ids,target)),i=>target=ids[i]));
        var pin=new CheckBox{Content="置顶此对话",IsChecked=c.Pinned,Margin=new Thickness(6,14,6,14)};p.Children.Add(pin);
        p.Children.Add(Row(Btn("删除对话",()=>{if(Confirm("永久删除此账号本机的该条对话？")){history.Chats.Remove(c);if(c==activeChat){activeChat=null;ResetWorkspace();draft="";mode="ask";attached.Clear();}w.Close();SaveHistory();BuildWorkspace();}}),
            Btn("导出文本",()=>{var pick=new SaveFileDialog{FileName="GPT-API.md",Filter="Markdown|*.md"};if(pick.ShowDialog(w)==true)File.WriteAllText(pick.FileName,string.Join("\n\n",c.Items.Select(l=>"## "+(l.Role=="user"?"我":l.Model)+"\n\n"+l.Text)),Utf8);}),
            Btn("保存",()=>{if(title.Text.Trim()=="")return;if(c==activeChat&&target!=c.Project)ResetWorkspace();c.Project=target;c.Pinned=pin.IsChecked==true;c.Title=title.Text.Trim();if(c==activeChat)project=target;w.Close();SaveHistory();BuildWorkspace();},true)));
        w.Content=p;w.ShowDialog();
    }
    void Projects(){
        if(working!=null)return;
        var w=PanelWindow("项目与文件夹",560,430);var p=new StackPanel{Margin=new Thickness(20)};var create=Box();
        p.Children.Add(Txt("项目与文件夹",19,true));p.Children.Add(Note("项目用于整理本机对话。使用斜杠分隔子文件夹，例如 设计组/春季。文件夹分组不授予磁盘访问权限。"));
        var ids=new[]{""}.Concat(history.Projects).ToArray();string selected=project;
        p.Children.Add(Choice(ids.Select(v=>v==""?"全部对话":v).ToArray(),Math.Max(0,Array.IndexOf(ids,selected)),i=>selected=ids[i]));
        p.Children.Add(Row(Btn("切换项目",()=>{project=selected;w.Close();NewThread();},true),Btn("移除分组",()=>{
            if(selected!=""&&Confirm("只移除该分组，保留对话和磁盘文件。")){history.Projects.Remove(selected);foreach(var c in history.Chats.Where(x=>x.Project==selected))c.Project="";project="";w.Close();SaveHistory();NewThread();}
        })));
        p.Children.Add(Txt("新项目或文件夹名称"));p.Children.Add(create);
        p.Children.Add(Btn("创建并进入",()=>{string name=create.Text.Trim();if(name==""||name.Length>90||history.Projects.Contains(name))throw new Exception("请输入未使用的名称，最多 90 字。");history.Projects.Add(name);project=name;w.Close();SaveHistory();NewThread();},true));
        w.Content=p;w.ShowDialog();
    }
    bool HasRight(string key){return !PersonalMode&&Strings(UserData,"operations").Contains(key);}
    void BuildWorkspace(){
        if(history==null||UserData==null)return;
        CloseMenu();
        var grid=new Grid{Background=bg};BuildRail(grid);
        var main=new DockPanel{Margin=new Thickness(18,5,18,16)};Grid.SetColumn(main,1);grid.Children.Add(main);
        bool empty=activeChat==null||activeChat.Items.Count==0;
        var bar=new DockPanel{IsEnabled=working==null,Height=38};DockIt(main,bar,Dock.Top);
        if(railHidden)DockIt(bar,Tiny("rail","展开侧栏  Ctrl+B",()=>{railHidden=false;BuildWorkspace();}),Dock.Left);
        if(voice!="")DockIt(bar,Quiet("当前插件",Agents,Row(Symbol("plugin",15),Caption("  "+voice,12.5,muted))),Dock.Right);
        if(!empty||project!=""){
            var title=Caption(empty?project:activeChat.Title,13,muted);
            title.Margin=new Thickness(6,0,6,0);bar.Children.Add(title);
        }
        var tray=new Grid{MaxWidth=748,Margin=new Thickness(0,5,0,1)};
        tray.RowDefinitions.Add(new RowDefinition{Height=GridLength.Auto});tray.RowDefinitions.Add(new RowDefinition{Height=GridLength.Auto});
        var context=new StackPanel{Orientation=Orientation.Horizontal,IsEnabled=working==null,Margin=new Thickness(5,0,5,0)};
        var scope=Quiet("当前环境",LocalSettings,Row(Symbol("laptop",15),Caption(PersonalMode?"  个人 Key":"  此计算机",12.5)));
        scope.ToolTip=PersonalMode?"直连 OpenAI · 仅本次登录使用 Key":"本机历史与账号设置";context.Children.Add(scope);
        var workspace=(WorkspaceName??"");
        var folderText=Caption("  "+(workspace!=""?workspace:project!=""?project:"选择项目"),12.5,workspace==""?muted:ink);
        folderText.MaxWidth=210;folderText.Margin=new Thickness(0,0,6,0);
        Button folder=null;folder=Quiet("选择项目",()=>{
            if(workspace==""){if(HasRight("files"))ChooseWorkspace();else Projects();return;}
            var menu=MenuStack();MenuAction(menu,"folder","更换项目目录",ChooseWorkspace);
            MenuAction(menu,"","断开项目目录",()=>{ResetWorkspace();BuildWorkspace();});Flyout(folder,menu);
        },Row(Symbol("folder",15,muted),folderText,Symbol("down",11,muted)));
        folder.ToolTip=HasRight("files")?"选择本次聊天可访问的文件夹":"选择本机对话分组";context.Children.Add(folder);
        if(WorkspaceGit&&HasRight("terminal")){
            var git=Quiet("审查当前仓库",()=>ShowTask("git"),Row(Symbol("git",15,muted),Caption(" Git",12.5,muted)));
            git.ToolTip="已识别 Git 仓库，点击查看变更";context.Children.Add(git);
        }
        var panel=new Border{CornerRadius=new CornerRadius(15,15,0,0),Background=rail,Child=context,Padding=new Thickness(0,3,0,10),Margin=new Thickness(12,0,12,-10)};
        tray.Children.Add(panel);
        var compose=Compose();Grid.SetRow(compose,1);tray.Children.Add(compose);
        DockIt(main,tray,Dock.Bottom);
        timeline=new StackPanel{MaxWidth=778,Margin=new Thickness(6,8,6,10)};
        scroll=new ScrollViewer{Content=timeline,VerticalScrollBarVisibility=ScrollBarVisibility.Auto,HorizontalScrollBarVisibility=ScrollBarVisibility.Disabled};
        if(empty){
            var intro=new StackPanel{VerticalAlignment=VerticalAlignment.Center,HorizontalAlignment=HorizontalAlignment.Center,Margin=new Thickness(10,18,10,0)};
            intro.Children.Add(Miku("welcome",84));var greet=Txt("今天想做些什么？",24,true);greet.HorizontalAlignment=HorizontalAlignment.Center;greet.Margin=new Thickness(0,13,0,0);intro.Children.Add(greet);
            main.Children.Add(intro);
        }else{
            foreach(var item in activeChat.Items)Bubble(item);main.Children.Add(scroll);scroll.ScrollToEnd();
        }
        Content=grid;
    }
    void Recompose(){
        int caret=composer==null?draft.Length:composer.CaretIndex;
        SaveHistory();BuildWorkspace();composer.Focus();composer.CaretIndex=Math.Min(caret,composer.Text.Length);
    }
    void ApprovalMenu(Button anchor){
        var items=MenuStack(224);
        for(int i=0;i<policies.Length;i++){
            int id=i;
            MenuAction(items,"shield",policyNames[i],async ()=>{
                if(mode!=policies[id]){
                    mode=policies[id];
                    if(engine!=null)try{await Pipe(new{op="resetApprovals"});}catch{ResetWorkspace();}
                    if(UserData!=null)Recompose();
                }
            },mode==policies[i]);
        }
        Divider(items);
        items.Children.Add(Note("代我批准可连续读取文件和查版本。写入、删除和安装仍需确认。"));
        Flyout(anchor,items);
    }
    void ModelMenu(Button anchor,J[] models,string[] levels){
        var menu=MenuStack(260);
        bool imageMode=AsksForPicture(draft)&&B(UserData,"images")&&Models("image").Length>0;
        if(imageMode)models=Models("image");
        if(!imageMode&&levels.Length>1){
            var selected=Caption(EffortLabel(effortId),13,accent,true);
            var title=new DockPanel{Margin=new Thickness(10,8,10,0)};DockIt(title,selected,Dock.Right);title.Children.Add(Caption("思考深度",13,ink,true));menu.Children.Add(title);
            var slider=new Slider{Minimum=0,Maximum=levels.Length-1,TickFrequency=1,IsSnapToTickEnabled=true,IsMoveToPointEnabled=true,Value=Array.IndexOf(levels,effortId),Margin=new Thickness(8,6,8,0),ToolTip="调整思考深度"};
            slider.Template=depthStyle;slider.Foreground=accent;slider.Background=new LinearGradientBrush(Hue(soft),Hue(accent),0);
            var labels=new System.Windows.Controls.Primitives.UniformGrid{Rows=1,Columns=levels.Length};
            foreach(var lvl in levels){
                int index=Array.IndexOf(levels,lvl);
                var step=Quiet(EffortLabel(lvl),()=>slider.Value=index,Caption(EffortLabel(lvl),11,muted));step.Padding=new Thickness(1);step.MinHeight=22;labels.Children.Add(step);
            }
            slider.ValueChanged+=(s,e)=>{effortId=levels[(int)Math.Round(slider.Value)];selected.Text=EffortLabel(effortId);depthBadge.Text=" "+selected.Text;SaveHistory();};
            menu.Children.Add(slider);menu.Children.Add(labels);Divider(menu);
        }else if(imageMode){
            menu.Children.Add(Note("尺寸与画质"));var sizes=new[]{"1024x1024","1536x1024","1024x1536"};var qualities=new[]{"low","medium","high"};
            menu.Children.Add(Row(Choice(sizes,Array.IndexOf(sizes,imageSize),i=>imageSize=sizes[i]),Choice(new[]{"低","中","高"},Array.IndexOf(qualities,quality),i=>quality=qualities[i])));Divider(menu);
        }
        var choices=MenuStack(236);
        foreach(var m in models){
            var name=S(m,"label");
            MenuAction(choices,"",name,()=>{if(imageMode)imageChoice=S(m,"id");else if(modelId!=S(m,"id")){modelId=S(m,"id");effortId="";}Recompose();},(imageMode?(imageChoice!=""?imageChoice:S(models[0],"id")):modelId)==S(m,"id"));
        }
        menu.Children.Add(new ScrollViewer{Content=choices,MaxHeight=Math.Min(275,Math.Max(116,ActualHeight-345)),VerticalScrollBarVisibility=ScrollBarVisibility.Auto,HorizontalScrollBarVisibility=ScrollBarVisibility.Disabled});
        if(PersonalMode&&B(session,"model_list_restricted"))menu.Children.Add(Note("此 Key 无列模型权限，显示预设选项。"));
        Flyout(anchor,menu,true);
    }
    TextBlock depthBadge;
    static readonly string[] policies={"ask","auto","full"},policyNames={"请求批准","代我批准","完全访问"};
    string EffortLabel(string v){switch(v){case "none":return "关闭";case "low":return "低";case "medium":return "中";case "high":return "高";case "xhigh":return "超高";case "max":return "最高";default:return "默认";}}
    J[] Models(string kind){var allowed=Strings(UserData,"models");return Arr(session,"models").OfType<J>().Where(x=>S(x,"kind")==kind&&allowed.Contains(S(x,"id"))).ToArray();}
    Border Compose(){
        var body=new StackPanel();var models=Models("chat");
        var chosen=models.FirstOrDefault(x=>S(x,"id")==modelId)??models.FirstOrDefault();
        modelId=S(chosen,"id");
        composer=Box(draft);composer.AcceptsReturn=true;composer.AllowDrop=false;composer.BorderThickness=new Thickness(0);
        composer.TextWrapping=TextWrapping.Wrap;composer.Padding=new Thickness(9,6,9,6);composer.MinHeight=52;composer.MaxHeight=160;composer.FontSize=15;
        composer.VerticalScrollBarVisibility=ScrollBarVisibility.Auto;composer.VerticalContentAlignment=VerticalAlignment.Top;
        composer.IsReadOnly=working!=null;composer.TextChanged+=(s,e)=>draft=((TextBox)s).Text;
        composer.PreviewKeyDown+=(s,e)=>{if(e.Key==Key.Enter&&Keyboard.Modifiers==ModifierKeys.None){e.Handled=true;if(working==null)Submit();}};
        var overlay=new Grid();overlay.Children.Add(composer);
        composer.ToolTip="Enter 发送，Shift + Enter 换行";var hint=Note("随心输入");hint.FontSize=14;hint.VerticalAlignment=VerticalAlignment.Top;hint.Margin=new Thickness(13,12,0,0);hint.IsHitTestVisible=false;hint.Visibility=draft==""?Visibility.Visible:Visibility.Collapsed;
        composer.TextChanged+=(s,e)=>hint.Visibility=((TextBox)s).Text==""?Visibility.Visible:Visibility.Collapsed;overlay.Children.Add(hint);body.Children.Add(overlay);
        if(attached.Count>0){
            var files=new WrapPanel{IsEnabled=working==null};foreach(var f in attached)files.Children.Add(Btn(Path.GetFileName(f)+"  ×",()=>{attached.Remove(f);BuildWorkspace();}));body.Children.Add(files);
        }
        var foot=new DockPanel{Margin=new Thickness(2,3,2,1),LastChildFill=true};
        var send=Quiet(working==null?"发送":"停止",()=>{if(working==null)Submit();else working.Cancel();});
        var sendGlyph=new Border{Height=32,Width=32,CornerRadius=new CornerRadius(16),Background=accent,Child=Symbol(working==null?"send":"stop",19,Brushes.White)};
        send.Content=sendGlyph;send.Padding=new Thickness(0);send.MinHeight=32;send.ToolTip=working==null?"发送  Enter":"停止";send.Margin=new Thickness(6,0,0,0);
        DockIt(foot,send,Dock.Right);
        var levels=(new[]{""}).Concat(Strings(chosen,"reasoning_efforts")).Distinct().ToArray();
        if(!levels.Contains(effortId))effortId="";
        if(models.Length>0){
            var label=Caption(S(chosen,"label"),13,ink,true);label.MaxWidth=155;
            depthBadge=Caption(levels.Length>1?" "+EffortLabel(effortId):"",12.5,theme==2?Hex("#86DCD1"):accent,true);
            var arrow=Symbol("down",11,muted);arrow.Margin=new Thickness(6,0,0,0);
            Button select=null;select=Quiet("模型与思考深度",()=>ModelMenu(select,models,levels),Row(label,depthBadge,arrow));select.IsEnabled=working==null;
            var imageModels=Models("image");
            var picture=imageModels.FirstOrDefault(m=>S(m,"id")==imageChoice)??imageModels.FirstOrDefault();
            Action updateModelLabel=()=>{
                bool drawing=picture!=null&&B(UserData,"images")&&AsksForPicture(draft);
                label.Text=S(drawing?picture:chosen,"label");
                depthBadge.Text=!drawing&&levels.Length>1?" "+EffortLabel(effortId):"";
                select.ToolTip=drawing?"图片模型、尺寸与画质":"模型与思考深度";
            };
            updateModelLabel();composer.TextChanged+=(s,e)=>updateModelLabel();DockIt(foot,select,Dock.Right);
        }else DockIt(foot,Note("没有可用模型"),Dock.Right);
        var controls=Row();controls.IsEnabled=working==null;
        var plus=Tiny("plus","添加文件或图片",PickFiles,19);controls.Children.Add(plus);
        if(!PersonalMode&&Strings(UserData,"operations").Length>0){
            var policy=Caption(policyNames[Math.Max(Array.IndexOf(policies,mode),0)],12.5,mode=="full"?Hex(theme==2?"#FFA966":"#B7420D"):ink);
            policy.Margin=new Thickness(0,0,5,0);Button approval=null;
            approval=Quiet("操作审批",()=>ApprovalMenu(approval),Row(policy,Symbol("down",11,muted)));
            approval.ToolTip="操作审批";controls.Children.Add(approval);
        }
        var canSend=new Action(()=>{bool allow=working!=null||(modelId!=""||IsLocalRequest(draft))&&(!string.IsNullOrWhiteSpace(draft)||attached.Count!=0);send.IsEnabled=allow;});
        canSend();composer.TextChanged+=(s,e)=>canSend();
        foot.Children.Add(controls);body.Children.Add(foot);
        var frame=Card(body,paper,10,19);frame.BorderBrush=edge;
        frame.Effect=new System.Windows.Media.Effects.DropShadowEffect{Opacity=theme==2?.16:.06,BlurRadius=14,ShadowDepth=3,Direction=270};
        composer.GotKeyboardFocus+=(s,e)=>frame.BorderBrush=accent;
        composer.LostKeyboardFocus+=(s,e)=>frame.BorderBrush=edge;
        frame.AllowDrop=true;frame.PreviewDragOver+=(s,e)=>{e.Effects=e.Data.GetDataPresent(DataFormats.FileDrop)&&working==null?DragDropEffects.Copy:DragDropEffects.None;e.Handled=true;};
        frame.PreviewDrop+=(s,e)=>{e.Handled=true;if(working==null&&e.Data.GetDataPresent(DataFormats.FileDrop))try{AddFiles((string[])e.Data.GetData(DataFormats.FileDrop));}catch(Exception ex){Warn(ex.Message);}};
        return frame;
    }
}
}
